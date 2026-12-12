"""Run MCP SDK approval scenarios in disposable native Linux Cockpit sessions."""

import argparse
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.request


ROOT = Path(__file__).resolve().parents[2]
SCENARIOS = {
    "stop-approval": "OSG_MCP_STOP_APPROVAL_NATIVE",
    "desktop-settings-approval": "OSG_MCP_DESKTOP_SETTINGS_APPROVAL",
    "assistant-lifecycle": "OSG_MCP_ASSISTANT_LIFECYCLE",
    "approval-restart": "OSG_MCP_APPROVAL_RESTART_NATIVE",
    "cancel-under-load": "OSG_MCP_APPROVAL_RESTART_NATIVE",
    "urgent-ledger": "OSG_MCP_URGENT_LEDGER",
    "adapter-decisions": "OSG_MCP_ADAPTER_DECISIONS",
    "yolo-external-approval": "OSG_MCP_YOLO_EXTERNAL_APPROVAL_NATIVE",
    "restore-fence": "OSG_MCP_RESTORE_FENCE",
    "prepared-profile-discard": "OSG_MCP_MOUNTED_PROFILE_NATIVE",
    "controller-reassign": "OSG_MCP_CONTROLLER_REASSIGN_NATIVE",
    "settings-observation": "OSG_MCP_SETTINGS_OBSERVATION_NATIVE",
    "designer-compiler": "OSG_MCP_DESIGNER_COMPILER_NATIVE",
    "expiry-approval": "OSG_MCP_EXPIRY_APPROVAL_NATIVE",
}


def build(scratch):
    target = Path(os.environ.get("CARGO_TARGET_DIR", scratch / "target")).resolve()
    subprocess.run([
        "cargo", "build", "--locked", "--manifest-path", "src-tauri/Cargo.toml",
        "--bin", "osg-cockpit", "--target-dir", target,
    ], check=True)
    fixture = scratch / "managed-acp"
    shutil.copytree(ROOT / "tests/fixtures/managed-acp", fixture, ignore=shutil.ignore_patterns("target"))
    # Resolve the fixture's serde_json and ureq from the desktop's pinned dependencies.
    shutil.copyfile(ROOT / "src-tauri/Cargo.lock", fixture / "Cargo.lock")
    subprocess.run([
        "cargo", "build", "--offline", "--manifest-path", fixture / "Cargo.toml",
        "--target-dir", target,
    ], check=True)
    return target / "debug"


def build_cleanup_probe(scratch, binaries):
    # Keep the optional native client probe out of the shipped application.
    probe = scratch / "cleanup-peer"
    (probe / "src").mkdir(parents=True)
    service = ROOT / "crates/companion-service"
    shutil.copyfile(ROOT / "tests/fixtures/native-client-io-probe.rs", probe / "src/main.rs")
    shutil.copyfile(service / "Cargo.lock", probe / "Cargo.lock")
    (probe / "Cargo.toml").write_text(
        '[package]\nname="cockpit-cleanup-peer"\nversion="0.0.0"\nedition="2021"\n'
        '[dependencies]\nserde_json="1"\n'
        f'osg-companion-service={{path={json.dumps(str(service))}}}\n',
        encoding="utf-8",
    )
    subprocess.run([
        "cargo", "build", "--offline", "--manifest-path", probe / "Cargo.toml",
        "--target-dir", binaries.parent,
    ], check=True)


def run_scenario(name, root, binaries):
    home = root / name
    home.mkdir(mode=0o700)
    runtime = home / "runtime"
    runtime.mkdir(mode=0o700)
    for provider in ["claude-agent-acp", "codex-acp", "gemini", "opencode", "openma-pi-acp"]:
        shutil.copy2(binaries / "cockpit-synthetic-acp", home / provider)
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        inspector = f"127.0.0.1:{sock.getsockname()[1]}"
    # No host data roots, credentials, running login keyring or real ACP adapters.
    env = {
        "PATH": f"{home}{os.pathsep}{os.environ['PATH']}",
        "HOME": str(home), "XDG_RUNTIME_DIR": str(runtime), "LANG": "C.UTF-8",
        "OSG_SQLITE_DATABASE": str(home / "cockpit.sqlite3"),
        "OSG_DCS_BIOS_CONFIG": str(home / "dcs-bios.json"),
        "OSG_LOCAL_GATEWAYS_ONLY": "1", "OSG_SIMULATION_NAMESPACE": "mcp-acceptance",
        "OSG_ACP_NATIVE_FIXTURE_DIR": str(home),
        "WEBKIT_INSPECTOR_HTTP_SERVER": inspector, "WEBKIT_DISABLE_DMABUF_RENDERER": "1",
        "OSG_MCP_WEBKIT_URL": f"http://{inspector}", SCENARIOS[name]: "1",
    }
    scenario = "approval-restart" if name == "cancel-under-load" else name
    if scenario in {"assistant-lifecycle", "approval-restart"}:
        env["OSG_MCP_RESTART_EXECUTABLE"] = str(binaries / "osg-cockpit")
    if name == "cancel-under-load":
        env["OSG_MCP_CANCEL_UNDER_LOAD"] = "1"
    if name == "controller-reassign":
        build_cleanup_probe(root, binaries)
        env["OSG_MCP_CLEANUP_RESTART_EXECUTABLE"] = str(binaries / "osg-cockpit")
        env["OSG_MCP_CLEANUP_COMPANION_PROBE"] = str(binaries / "cockpit-cleanup-peer")
    print(f"Running {name}", flush=True)
    subprocess.run([
        "xvfb-run", "-a", "dbus-run-session", "--", "bash", "-euc", """
            printf %s ephemeral-ci-keyring | gnome-keyring-daemon --unlock --components=secrets
            if [[ ! -v OSG_MCP_CLEANUP_RESTART_EXECUTABLE && ! -v OSG_MCP_RESTART_EXECUTABLE ]]; then
                "$1" &
                app=$!
                trap 'kill "$app" 2>/dev/null || true; wait "$app" || true' EXIT
            fi
            node --test "$2"
        """, "launch", binaries / "osg-cockpit", f"tests/ui/mcp-{scenario}-native.mjs",
    ], env=env, check=True, timeout=220)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scenarios", nargs="*", help=", ".join(SCENARIOS))
    args = parser.parse_args()
    selected = args.scenarios or list(SCENARIOS)
    if not set(selected).issubset(SCENARIOS) or len(set(selected)) != len(selected):
        parser.error("Choose distinct scenarios from " + ", ".join(SCENARIOS))
    os.chdir(ROOT)
    scratch = ROOT.parent / ".research"
    scratch.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="mcp-approvals-", dir=scratch) as directory:
        root = Path(directory)
        binaries = build(root)
        with socket.socket() as test_port:
            test_port.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            test_port.bind(("127.0.0.1", 1420))
        with subprocess.Popen([
            "node", "node_modules/vite/bin/vite.js", "--host", "127.0.0.1",
        ], env={**os.environ, "TAURI_ENV_PLATFORM": "linux"}) as vite:
            try:
                for _ in range(120):
                    if vite.poll() is not None:
                        raise RuntimeError("The private Cockpit dev server exited during startup")
                    try:
                        with urllib.request.urlopen("http://127.0.0.1:1420/", timeout=1):
                            break
                    except OSError:
                        time.sleep(0.25)
                else:
                    raise TimeoutError("The Cockpit dev server did not start")
                failed = []
                for name in selected:
                    if vite.poll() is not None:
                        raise RuntimeError("The Cockpit dev server exited before " + name)
                    try:
                        run_scenario(name, root, binaries)
                    except (subprocess.CalledProcessError, subprocess.TimeoutExpired):
                        failed.append(name)
                if failed:
                    raise SystemExit("Failed MCP approval scenarios: " + ", ".join(failed))
            finally:
                vite.terminate()


if __name__ == "__main__":
    main()
