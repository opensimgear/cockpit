#!/usr/bin/env python3
"""Opt-in whole-development-app interruption and explicit owned key recovery.

Only the applied native ProfileSession submits input. The receive-only window,
this harness and its CDP bridge remain outside the interrupted application tree.
"""
import argparse
import ctypes
from ctypes import wintypes
import importlib.util
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import time
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("desktop_game", ROOT / "scripts/desktop-game-native.py")
game = importlib.util.module_from_spec(spec)
spec.loader.exec_module(game)
spec = importlib.util.spec_from_file_location("crash_latency", ROOT / "scripts/desktop-latency-native.py")
latency = importlib.util.module_from_spec(spec)
spec.loader.exec_module(latency)
native, mapping, companion = latency.native, latency.mapping, latency.companion
KEY_A = {"kind": "key", "key": 4}


def finish_descendant(kernel, handle):
    """A pinned WebView or console child can exit as its parent goes away."""
    state = kernel.WaitForSingleObject(handle, 0)
    if state == 0:  # WAIT_OBJECT_0
        return
    if state != 258:  # WAIT_TIMEOUT
        raise RuntimeError("Cannot verify pinned descendant state")
    if not kernel.TerminateProcess(handle, 97):
        error = ctypes.get_last_error()
        # ERROR_ACCESS_DENIED also occurs when termination is already in
        # progress. Only accept that race on this same, now signalled handle.
        if error != 5 or kernel.WaitForSingleObject(handle, 1000) != 0:
            raise OSError(error, "Unable to stop owned application descendant")


class ProcessEntry(ctypes.Structure):
    _fields_ = [("dwSize", wintypes.DWORD), ("cntUsage", wintypes.DWORD),
        ("th32ProcessID", wintypes.DWORD), ("th32DefaultHeapID", ctypes.c_size_t),
        ("th32ModuleID", wintypes.DWORD), ("cntThreads", wintypes.DWORD),
        ("th32ParentProcessID", wintypes.DWORD), ("pcPriClassBase", wintypes.LONG),
        ("dwFlags", wintypes.DWORD), ("szExeFile", wintypes.WCHAR * 260)]


class Windows(game.Windows):
    """Terminate handles pinned to one verified development application tree."""
    def __init__(self):
        super().__init__()
        self.interrupted = False
        for function, args, result in [
            (self.kernel.CreateToolhelp32Snapshot, [wintypes.DWORD, wintypes.DWORD], wintypes.HANDLE),
            (self.kernel.Process32FirstW, [wintypes.HANDLE, ctypes.POINTER(ProcessEntry)], wintypes.BOOL),
            (self.kernel.Process32NextW, [wintypes.HANDLE, ctypes.POINTER(ProcessEntry)], wintypes.BOOL),
            (self.kernel.TerminateProcess, [wintypes.HANDLE, wintypes.UINT], wintypes.BOOL)]:
            function.argtypes, function.restype = args, result

    def parents(self):
        snapshot = self.kernel.CreateToolhelp32Snapshot(2, 0)
        assert snapshot not in (None, ctypes.c_void_p(-1).value), ctypes.get_last_error()
        try:
            entry, result = ProcessEntry(), {}
            entry.dwSize = ctypes.sizeof(entry)
            success = self.kernel.Process32FirstW(snapshot, ctypes.byref(entry))
            while success:
                result[entry.th32ProcessID] = entry.th32ParentProcessID
                success = self.kernel.Process32NextW(snapshot, ctypes.byref(entry))
            assert len(result) < 65536, "Unbounded process snapshot"
            return result
        finally:
            self.kernel.CloseHandle(snapshot)

    def open_exact(self, identity):
        handle = self.kernel.OpenProcess(0x1000 | 0x100000 | 1, False, identity["pid"])
        assert handle, "Cannot pin owned process for interruption"
        try:
            assert self.kernel.WaitForSingleObject(handle, 0) == 258, "Owned process exited before interruption"
            buffer, size = ctypes.create_unicode_buffer(32768), wintypes.DWORD(32768)
            assert self.kernel.QueryFullProcessImageNameW(handle, 0, buffer, ctypes.byref(size))
            created, exited, kernel, user = (wintypes.FILETIME() for _ in range(4))
            assert self.kernel.GetProcessTimes(handle, *map(ctypes.byref, [created, exited, kernel, user]))
            assert str((created.dwHighDateTime << 32) | created.dwLowDateTime) == identity["created"]
            assert self.path(buffer.value) == self.path(identity["executable"])
            return handle
        except BaseException:
            self.kernel.CloseHandle(handle)
            raise

    def interrupt(self, root, executable, receiver_pid):
        assert self.path(root["executable"]) == self.path(executable) and self.exact(root)
        parents, owned = self.parents(), {root["pid"]: root}
        while True:
            additions = {}
            for pid, parent in parents.items():
                if parent in owned and pid not in owned:
                    identity = self.identity(pid)
                    if identity:
                        assert int(identity["created"]) >= int(owned[parent]["created"]), "Recycled parent PID"
                        additions[pid] = dict(identity, parentPid=parent)
            if not additions:
                break
            owned.update(additions)
            assert len(owned) <= 40, "Development application tree exceeds acceptance bound"
        assert receiver_pid not in owned and os.getpid() not in owned and os.getppid() not in owned
        workers = [item for pid, item in owned.items() if pid != root["pid"] and self.path(item["executable"]) == self.path(executable)]
        assert len(workers) == 1 and workers[0]["parentPid"] == root["pid"], "Expected one private native worker child"
        console = self.path(str(Path(os.environ["SystemRoot"]) / "System32/conhost.exe"))
        webview = self.path(str(Path(os.environ["ProgramFiles(x86)"]) / "Microsoft/EdgeWebView/Application")) + os.sep
        for item in owned.values():
            path = self.path(item["executable"])
            known_webview = path.startswith(webview) and Path(path).name == "msedgewebview2.exe"
            known_console = path == console and item.get("parentPid") in (root["pid"], workers[0]["pid"])
            assert path == self.path(executable) or known_webview or known_console, "Unknown application descendant preserved: " + item["executable"]
        handles = {}
        try:
            for pid, item in owned.items():
                handles[pid] = self.open_exact(item)
            # All process objects are now pinned. Re-read ancestry so a PID
            # recycled between the initial snapshot and identity lookup cannot
            # authorize interruption of an unrelated process.
            pinned_parents = self.parents()
            for pid, item in owned.items():
                assert self.kernel.WaitForSingleObject(handles[pid], 0) == 258, "Owned process exited during verification"
                if pid != root["pid"]:
                    assert pinned_parents.get(pid) == item["parentPid"], "Application descendant ancestry changed"
            started = time.perf_counter_ns()
            # Kill the only input worker before its parent can close the pipe and
            # trigger graceful worker cleanup. No destructor or replay is run.
            self.interrupted = True
            assert self.kernel.TerminateProcess(handles[workers[0]["pid"]], 97), ctypes.get_last_error()
            assert self.kernel.TerminateProcess(handles[root["pid"]], 97), ctypes.get_last_error()
            parent_terminated = time.perf_counter_ns()
            for pid in reversed(list(owned)):
                if pid not in (root["pid"], workers[0]["pid"]):
                    finish_descendant(self.kernel, handles[pid])
            for handle in handles.values():
                assert self.kernel.WaitForSingleObject(handle, 5000) == 0, "Owned application process survived termination"
            assert not self.matching(executable), "Development native app or input worker survived interruption"
            return dict(tree=list(owned.values()), worker=workers[0], method="TerminateProcess on exact opened identity handles; private worker then main application then its snapshotted WebView descendants", workerToParentTerminationNs=str(parent_terminated - started))
        finally:
            for handle in handles.values():
                self.kernel.CloseHandle(handle)


class NativeCockpit(native.NativeCockpit):
    def request(self, command, **fields):
        request = urllib.request.Request(self.endpoint, json.dumps(dict(command=command, **fields)).encode(),
            {"Content-Type": "application/json", "Authorization": "Bearer " + os.environ["OSG_NATIVE_BRIDGE_TOKEN"]})
        with urllib.request.urlopen(request, timeout=75) as response:
            result = response.read(2 * 1024 * 1024 + 1)
        assert len(result) <= 2 * 1024 * 1024
        return json.loads(result)


def desktop(service):
    return mapping.state(service, "profile_desktop_status", "desktop")


def key_events(path, start, scan_codes):
    events = native.injected_events(path)[start:]
    # TranslateMessage can derive WM_CHAR from an injected key message. It is
    # not a second native submission; preserve it in raw receiver evidence.
    assert all(event["message"] in (256, 257, 258) and event.get("scanCode") in scan_codes and event.get("extended") == 0 for event in events), "Unexpected injected control in bounded key acceptance"
    return [event for event in events if event["message"] in (256, 257)]


def journal(service, owner):
    record = latency.control(service, "crash_recovery_record", key=f"profile-desktop-{owner['session']}-{owner['generation']}.json")
    assert record and record["revision"] > 0, "Missing durable recovery record for the exact run"
    return record


def verify_app(service, app):
    storage = latency.control(service, "crash_storage")
    assert storage["healthy"] and int(storage["processId"]) == app["pid"], storage


def exact_foreground(windows, target):
    observed = windows.foreground()
    assert observed["window"] == int(target["window"]) and observed["identity"] == target["identity"], observed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bridge", required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--receiver", type=Path, required=True)
    parser.add_argument("--receiver-window", required=True)
    parser.add_argument("--executable", type=Path, required=True)
    parser.add_argument("--interrupt", action="store_true")
    args = parser.parse_args()
    assert args.interrupt and os.environ.get("OSG_DESKTOP_CRASH_NATIVE") == "1" and os.environ.get("OSG_DESKTOP_NATIVE_INJECT") == "1", "Whole-app interruption and native injection require both opt-ins and --interrupt"
    assert os.name == "nt" and os.environ.get("OSG_SQLITE_DATABASE") and os.environ.get("WEBVIEW2_USER_DATA_FOLDER")
    service, windows = NativeCockpit(args.bridge), Windows()
    executable = str(args.executable.resolve(strict=True))
    assert Path(executable).is_file()
    applications = windows.matching(executable)
    assert len(applications) == 1, "Expected exactly one running workspace dev app and no desktop input workers"
    app_before = applications[0]
    verify_app(service, app_before)
    before, profile_before = desktop(service), service.profiles("profile_status")["profileSession"]
    assert before["qualified"] and not before["enabled"] and profile_before["state"] == "stopped" and profile_before["owner"] is None
    assert service.profiles("profile_status")["session"]["selectionMode"] == "manual"
    publication = latency.compiled_publication()
    paired = os.environ.get("OSG_DESKTOP_CRASH_KEY_PAIR") == "1"
    controls = [KEY_A, {"kind": "key", "key": 5}] if paired else [KEY_A]
    scan_codes = (30, 48) if paired else (30,)
    evidence = dict(actualNativeCockpit=True, actualWholeAppInterruption=False, injected=False, explicitRecovery=False,
        virtualControllers=0, productionQualified=False, hardwareTested=False, gameTested=False,
        measurement="Native ACK counts, exact Win32 process ownership, durable journal and receiver-observed injected key edges.", keyPair=paired, checks=[], desktopBefore=before, appBefore=app_before)
    peer, interrupted, recovered, listener_enabled, owner, saved = None, False, False, None, None, None
    instance = "desktop-crash-" + uuid.uuid4().hex[:12]
    event_start = len(native.injected_events(args.receiver))
    def edges():
        return key_events(args.receiver, event_start, scan_codes)
    def observed(*messages):
        return sorted((event["scanCode"], event["message"]) for event in edges()) == sorted(
            (scan, message) for scan in scan_codes for message in messages)
    try:
        listener_before = companion.operator(service, "companion_status").get("listener", {})
        listener_enabled = listener_before.get("enabled", False)
        evidence["listenerBefore"] = listener_before
        if not listener_enabled:
            with socket.socket() as probe:
                probe.bind(("127.0.0.1", 0))
                port = probe.getsockname()[1]
            companion.operator(service, "companion_enable", address="127.0.0.1", advertisedHost="127.0.0.1", port=port, discovery=False)
        companion.publish(service, publication)
        peer = companion.Peer(service, instance)
        companion.operator(service, "companion_assign", companionId=instance, instanceId=instance, publicationHash=publication["publicationHash"])
        peer.open(instance, publication)
        document, assignments = latency.profile_for(service, [instance], publication, keys_only=True)
        document["name"] = "Actual crash key recovery " + uuid.uuid4().hex[:8]
        if paired:
            output = document["desktopOutputs"][0]
            output["ports"].append({**output["ports"][0], "id": "key-b", "name": "key-b"})
            output["actions"].append(dict(portId="key-b", action=dict(kind="key-hold", key=5)))
            binding = document["bindings"][0]
            document["bindings"].append({**binding, "id": "key-b", "to": {**binding["to"], "portId": "key-b"}})
        saved = mapping.save(service, document, assignments)
        target = mapping.wait_for(lambda: report if (report := native.receiver(args.receiver)).get("identity") else None, "Receive-only target is not ready")
        target["window"] = args.receiver_window
        receiver_identity = target["identity"]
        assert windows.exact(receiver_identity) and receiver_identity["pid"] not in (app_before["pid"], os.getpid(), os.getppid())
        latency.ownership.position_receiver(service, args.receiver, receiver_identity, keyboard_window=target["window"])
        saved, _, _ = latency.capture_profile_scope(service, saved, assignments, receiver_identity)
        mapping.state(service, "profile_desktop_configure", "desktop", enabled=True, scope=dict(kind="application"))
        latency.send(peer, [dict(controlId=latency.BUTTON, value=False)])
        owner = mapping.apply(service, saved)
        latency.ownership.position_receiver(service, args.receiver, receiver_identity, keyboard_window=target["window"])
        latency.send(peer, [dict(controlId=latency.BUTTON, value=False)])
        mapping.wait_for(lambda: desktop(service)["runtime"]["state"] == "active" and desktop(service)["runtime"]["waitingNeutral"] == [], "Neutral scoped desktop route did not arm")
        assert edges() == []
        exact_foreground(windows, target)
        latency.send(peer, [dict(controlId=latency.BUTTON, value=True)])
        def held():
            status = desktop(service)
            outcomes = status["runtime"].get("outcomes", [])
            acks = [next((outcome["acknowledgement"] for outcome in reversed(outcomes)
                if outcome["delivery"]["intent"] == {"kind": "held", "controls": [control]}
                and outcome["acknowledgement"]["attempted"] > 0), None) for control in controls]
            return acks if status["runtime"]["backend"]["held"] == controls and all(acks) else None
        acks = mapping.wait_for(held, "No acknowledged native key holds")
        for ack in acks:
            assert ack["ok"] and ack["attempted"] == ack["confirmed"] == 1 and not ack["uncertain"] and not ack["skipped"]
        assert len({ack["sequence"] for ack in acks}) == 1, "Both paired presses must share one native request"
        mapping.wait_for(lambda: observed(256), "Receiver did not observe the exact key downs")
        record = journal(service, owner)
        journal_before = record["payload"]
        assert journal_before["held"] == controls and journal_before["journalOwner"] == {"session": owner["session"], "generation": str(owner["generation"])}
        assert journal_before["journalScope"] == {"kind": "application", "identity": receiver_identity}
        evidence.update(appliedOwner=owner, heldAcknowledgement=acks[0], heldAcknowledgements=acks, receiverIdentity=receiver_identity, journalBefore=record, profile=saved, assignments=assignments)
        evidence["injected"] = True
        evidence["checks"].append("One authenticated WSS button produced the exact receiver-observed and acknowledged application-scoped holds with durable run ownership")
        # No live peer request is sent after this boundary. Socket EOF after the
        # worker and app are gone cannot cause graceful input cleanup.
        peer.paused.set()
        exact_foreground(windows, target)
        evidence["interruption"] = windows.interrupt(app_before, executable, receiver_identity["pid"])
        interrupted = True
        evidence["actualWholeAppInterruption"] = True
        interrupted_record = journal(service, owner)
        evidence["journalAfterInterruption"] = interrupted_record
        # Restart the same development executable, with the same explicit debug
        # qualification and CDP setting. Vite is a separate existing dev server.
        env = {key: value for key, value in os.environ.items() if key != "OSG_NATIVE_BRIDGE_TOKEN"}
        startup = subprocess.STARTUPINFO()
        startup.dwFlags |= subprocess.STARTF_USESHOWWINDOW
        startup.wShowWindow = 0
        with args.output.with_suffix(".restart.log").open("wb") as log:
            restarted = subprocess.Popen([str(executable)], cwd=ROOT, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log, startupinfo=startup, creationflags=subprocess.CREATE_NO_WINDOW)
        restart_identity = mapping.wait_for(lambda: windows.identity(restarted.pid), "Restarted native dev app has no exact identity")
        assert windows.path(restart_identity["executable"]) == windows.path(executable) and restart_identity != app_before
        evidence["appAfter"] = restart_identity
        verify_app(service, restart_identity)
        assert interrupted_record == record, "Crash altered the committed exact-owner recovery record"
        assert windows.exact(receiver_identity) and observed(256)
        evidence["checks"].append("The private worker, dev app and owned WebView processes terminated without Drop. The receiver survived and the exact holds remained recorded.")
        restart_status = service.profiles("profile_status")["profileSession"]
        restart_desktop = desktop(service)
        assert restart_status["state"] == "recovery-needed" and restart_status["owner"] is None and restart_status["appliedSnapshot"] is None
        assert restart_desktop["runtime"]["state"] == "recovery-needed"
        time.sleep(.3)
        assert len(windows.matching(executable)) == 1, "Ordinary startup spawned an input worker"
        assert observed(256), "Ordinary startup released or replayed keys"
        restart_record = journal(service, owner)
        assert restart_record == interrupted_record, "Startup mutated the recovery record before explicit recovery"
        evidence["ordinaryRestart"] = dict(profileSession=restart_status, desktop=restart_desktop, journal=restart_record, receiverEvents=edges())
        evidence["checks"].append("Ordinary whole-app restart exposes RecoveryNeeded with no owner, applied snapshot, input worker, release or replay")
        if windows.foreground()["window"] != int(target["window"]):
            args.receiver.with_suffix(".focus").write_text("focus")
            mapping.wait_for(lambda: windows.foreground()["window"] == int(target["window"]), "Cannot focus exact surviving receiver for recorded recovery")
        exact_foreground(windows, target)
        result = service.profiles("profile_recover")["profileSession"]
        mapping.wait_for(lambda: observed(256, 257), "Explicit recovery did not release exactly the recorded keys")
        recovered_record = journal(service, owner)
        assert recovered_record["revision"] > restart_record["revision"]
        journal_after = recovered_record["payload"]
        assert result["state"] == "stopped" and result["owner"] is None and result["appliedSnapshot"] is None
        assert journal_after["held"] == [] and journal_after["possibleHeld"] == [] and journal_after["inFlight"] is None
        assert journal_after["cleanupComplete"] and not journal_after["uncertain"] and journal_after["owners"] == [] and journal_after["runs"] == []
        assert journal_after["journalOwner"] == journal_before["journalOwner"] and journal_after["journalScope"] == journal_before["journalScope"]
        time.sleep(.2)
        assert observed(256, 257) and len(windows.matching(executable)) == 1
        recovered = True
        evidence.update(explicitRecovery=True, recovery=dict(profileSession=result, desktop=desktop(service), journal=recovered_record), receiverEvents=edges(), receiverRaw=native.receiver(args.receiver))
        evidence["checks"].append("Explicit recovery released only the recorded keys, preserved journal owner and scope, and left a clean stopped ProfileSession.")
    except Exception as error:
        interrupted = windows.interrupted
        evidence["actualWholeAppInterruption"] = interrupted
        evidence["failure"] = repr(error)
        evidence["needsRootCleanup"] = interrupted and not recovered
        raise
    finally:
        errors = []
        def cleanup(label, operation):
            try:
                return operation()
            except Exception as error:
                errors.append(label + ": " + str(error))
        if not interrupted or recovered:
            cleanup("Stop native profile", lambda: service.profiles("profile_stop"))
            cleanup("Disable output and restore scope", lambda: mapping.state(service, "profile_desktop_configure", "desktop", enabled=False, scope=before["scope"]))
            if saved:
                cleanup("Delete exact test profile", lambda: service.profiles("profile_delete", id=saved["id"], expectedRevision=saved["revision"]))
            if peer:
                cleanup("Unassign only test companion", lambda: companion.operator(service, "companion_unassign", instanceId=instance))
                cleanup("Revoke only test companion", lambda: companion.operator(service, "companion_revoke", companionId=instance))
            if listener_enabled is False:
                cleanup("Restore disabled listener", lambda: companion.operator(service, "companion_disable"))
            def verify():
                run, status = service.profiles("profile_status")["profileSession"], desktop(service)
                listener = companion.operator(service, "companion_status").get("listener", {})
                apps = windows.matching(executable)
                assert run["state"] == "stopped" and run["owner"] is None and not status["enabled"]
                assert status["scope"] == before["scope"]
                if listener_enabled is not None:
                    assert listener.get("enabled", False) == listener_enabled
                assert len(apps) == 1 and windows.exact(evidence.get("appAfter", app_before))
                if owner:
                    state = journal(service, owner)["payload"]
                    assert state["held"] == state["possibleHeld"] == state["owners"] == state["runs"] == [], state
                    assert state["cleanupComplete"] and not state["uncertain"] and state["inFlight"] is None, state
                    assert not edges() or observed(256, 257), edges()
                evidence["cleanupProven"] = True
                evidence["finalStatus"] = dict(profileSession=run, desktop=native.compact_desktop(status), listener=listener, nativeApps=apps)
            cleanup("Verify stopped restored dev app without input workers", verify)
        # A failed explicit recovery deliberately retains the owned journal,
        # enabled recovery settings and receive-only target for root coordination.
        if peer:
            cleanup("Close original WSS peer", peer.close)
        evidence["cleanupErrors"] = errors
        args.output.parent.mkdir(parents=True, exist_ok=True)
        args.output.write_text(json.dumps(evidence, indent=2) + "\n", encoding="utf-8")
        if errors and sys.exc_info()[0] is None:
            raise RuntimeError("; ".join(errors))
    print(json.dumps(dict(checks=evidence["checks"], explicitRecovery=evidence["explicitRecovery"], appAfter=evidence["appAfter"]), indent=2))


if __name__ == "__main__":
    main()
