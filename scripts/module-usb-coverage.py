#!/usr/bin/env python3
"""Measure native USB, profile inventory and compiler preview boundaries; require 71% lines per module."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
sys.path.insert(0, str(Path(__file__).resolve().parent))
from native_coverage_sources import expand_includes, measure_module, source_stamp


MODULES = ["profile_companion_retention", "profile_retired_recovery", "profile_game_orchestration_runtime", "profile_game_orchestration", "profile_session_launch_host", "profile_session_action_host", "profile_session_topology", "profile_session_launch", "profile_session_actions", "profile_session_visibility_host", "profile_companion_authoring", "profile_session_action_lease", "profile_automatic", "profile_game_launch", "profile_session_companion_host", "output_leases", "module_console", "module_usb", "module_usb_fleet", "module_configuration_routes",
           "profile_resources", "profile_resources_game", "profile_session_panels_io", "profile_session_panels_inputs", "profile_session_inspection", "profile_resource_sources", "profile_resource_ports", "profile_compilation", "profile_input_learning", "profile_session_companions", "profile_session_visibility", "profile_session_overrides", "game_activation", "game_activation_runtime", "profile_automatic_store"]
TEST_FILTERS = ["gateways::companion_retention::tests", "profile_retired_recovery::tests", "gateways::automatic::launch::runtime::tests", "gateways::automatic::launch::tests", "profile_session_host::launch::tests", "profile_session_host::action::tests", "profile_session::topology", "profile_session::launch", "profile_session_actions::tests", "profile_session_host::visibility::tests", "companion_host::authoring", "gateways::companion_authoring", "profile_session_action_lease::tests", "gateways::automatic::tests", "games::launch::tests", "input_learning", "output_leases", "module_", "profile_resource", "profile_compilation", "stm32::tests::events_", "stm32::tests::guarded_restoration", "stm32::tests::atomic_current_claim", "stm32::tests::endpoint_lease", "pico::workspace::tests::workspace_facade", "profile_panels_io", "profile_session_panels_inputs", "profile_session::inspection", "gateways::tests::applied_port_inspection_rejects_retired_owner_after_editor_save_updates_the_run", "gateways::tests::native_profile_and_browser_claims_use_the_same_configuration_gate", "profile_session_companions::tests", "profile_session_host::companion::tests", "profile_session_visibility::tests", "profile_session_overrides::tests", "game_activation", "profile_automatic_store"]


MODULES.append("stm32_publication")
TEST_FILTERS.append("stm32::publication::tests")
# The overrides module is a declaration-only facade; gate its actual native
# ownership actor and Coordinator integration, with their real shared fixtures.
MODULES.remove("profile_session_overrides")
MODULES.extend(["profile_publication", "profile_session_publication_host", "profile_session_virtual", "profile_recovery_transport"])
TEST_FILTERS.extend(["profile_session_virtual::tests", "profile_session_host::output_handoff_tests",
                     "gateways::recovery_transport::tests", "stm32::tests::recovery_transport"])
TEST_FILTERS.append("profile_session_overrides::publication")
MODULE_TEST_SOURCES = {
    "window_persistence": [],
    "companion/storage/panels": [],
    "system_inventory": [],
    "system_inventory_associations": [],
    "profile_recovery_transport": ["profile_recovery_transport_tests", "profile_recovery_transport_stm32_tests"],
    "profile_session_virtual": ["profile_session_output_handoff_tests"],
    "profile_publication": ["profile_publication_tests", "profile_publication_rebind_tests",
                            "profile_publication_action_tests"],
    "profile_session_publication_host": ["profile_publication_tests",
                                         "profile_publication_action_tests"],
    "profile_session_companion_host": ["profile_session_companion_host_tests", "profile_session/companion_offline_tests"],
    "profile_session/activation_heartbeat": ["profile_session/activation_heartbeat_tests",
                                             "profile_session/activation_output_tests",
                                             "profile_session/activation_phases"],
    "profile_session/companion_feedback": ["profile_session/companion_feedback_tests",
                                           "profile_session/companion_feedback_integration_tests"],
    "games/profiles/session_validation": ["games/profiles/session_validation_tests",
                                           "profile_session_games_tests"],
    "games/context/validation": ["game_context_runtime_tests", "game_context_runtime_tests_tail",
                                  "games/context/validation_tests"],
    "profile_session/game_publication": ["profile_session/game_publication_tests"],
}
MODULES.extend(["system_inventory", "system_inventory_associations",
                "module_usb/configuration_approval", "module_usb_fleet/configuration_approval",
                "stm32/configuration_approval"])
MODULE_TEST_SOURCES["module_usb/configuration_approval"] = ["module_usb/configuration_approval_tests"]
MODULE_TEST_SOURCES["module_usb_fleet/configuration_approval"] = ["module_usb_fleet_tests"]
MODULE_TEST_SOURCES["stm32/configuration_approval"] = ["stm32/configuration_approval_tests"]
TEST_FILTERS.append("system_inventory")
TEST_FILTERS.append("mcp::transport_tests::companion_prune_approval_tests")
TEST_FILTERS.append("stm32::tests::configuration_approval_tests")


def notification_modules(os_name, platform):
    if os_name == "nt":
        return ["transport/notifications/windows"]
    if platform == "darwin":
        # ffi.rs is extern declarations only; LLVM has no executable lines to
        # measure there. macos.rs exercises the declarations through its owner.
        return ["transport/notifications/macos"]
    return ["transport/notifications/linux"]


MODULES.append("companion/storage/panels")
TEST_FILTERS.append("companion_panels::tests")
MODULES.append("window_persistence")
TEST_FILTERS.append("window_persistence::tests")
MODULES.append("profile_session/companion_rebind")
TEST_FILTERS.append("profile_session_host::companion::rebind::tests")
MODULES.append("profile_session/health_policy")
TEST_FILTERS.append("profile_session_host::health_policy::tests")
MODULES.append("profile_session/admission_diagnostics")
TEST_FILTERS.append("profile_session_host::admission_diagnostics::tests")
MODULES.append("profile_session/activation_heartbeat")
TEST_FILTERS.append("profile_session_host::activation_heartbeat")
MODULES.append("profile_session/companion_feedback")
MODULES.append("profile_session/companion_pending")
TEST_FILTERS.append("profile_session_companions::")
MODULES.append("profile_resources/health")
TEST_FILTERS.append("profile_resources::health::tests")
MODULES.append("profile_resources/live_validation")
TEST_FILTERS.append("profile_resources::live_validation::tests")
MODULES.extend(["games/profiles/session_validation", "games/context/validation"])
TEST_FILTERS.extend(["profile_session_games::", "games::context_runtime::"])
MODULES.append("profile_session/game_publication")
TEST_FILTERS.append("profile_session_host::game_publication::")
MODULES.append("profile_resources/companion_catalogue")
TEST_FILTERS.append("profile_resources::companion_catalogue::tests")


WORKSPACE_MODULES = ["gateways/workspace/mod", "gateways/workspace/policy",
                     "gateways/workspace/publisher", "gateways/workspace/worker",
                     "stm32/workspace", "pico/workspace", "transport/notifications/mod",
                     "transport/notifications/directory"]
WORKSPACE_MODULES.extend(notification_modules(os.name, sys.platform))
MODULES.extend(WORKSPACE_MODULES)
for module in WORKSPACE_MODULES:
    MODULE_TEST_SOURCES[module] = []
MODULE_TEST_SOURCES["gateways/workspace/mod"] = [
    "gateways/workspace/tests", "gateways/workspace/command_tests", "gateways/workspace/lifecycle_tests",
    "gateways/workspace/renewal_tests"]
MODULE_TEST_SOURCES["stm32/workspace"] = ["stm32/workspace/tests", "stm32/workspace_tests"]
MODULE_TEST_SOURCES["pico/workspace"] = []
MODULE_TEST_SOURCES["transport/notifications/directory"] = ["transport/notifications/directory/tests"]
for platform in ["windows", "macos", "linux"]:
    if f"transport/notifications/{platform}" in WORKSPACE_MODULES:
        MODULE_TEST_SOURCES[f"transport/notifications/{platform}"] = [f"transport/notifications/{platform}/tests"]
TEST_FILTERS.extend(["gateways::workspace", "stm32::workspace", "workspace_tests", "transport::notifications"])

# Rust `mod` files are independent LLVM sources, unlike include! fragments.
# Gate each new input-stream implementation instead of measuring its facade.
USB_STREAM_MODULES = ["module_console/actor", "module_console/push", "module_usb_fleet/input_observations", "observations/service",
    "module_usb/input_binding", "module_usb/stream/mod", "module_usb/stream/model",
    "profile_session_panels_inputs/admission", "profile_session_panels_inputs/can",
    "profile_session_panels_inputs/control", "profile_session_panels_inputs/preparation",
    "profile_session_panels_inputs/source", "profile_session_panels_inputs/target",
    "profile_session_panels_inputs/usb", "profile_session_panels_inputs/usb_source",
    "transport/duplex/mod", "transport/duplex/sockets"]
USB_STREAM_MODULES.extend(["transport/duplex/windows_sockets"] if os.name == "nt" else [])
MODULES.extend(USB_STREAM_MODULES)
for module in USB_STREAM_MODULES:
    MODULE_TEST_SOURCES[module] = []
MODULE_TEST_SOURCES["module_console/actor"] = ["module_console/actor_tests"]
MODULE_TEST_SOURCES["module_usb_fleet/input_observations"] = ["module_usb_fleet/input_observations_tests"]
MODULE_TEST_SOURCES["observations/service"] = ["observations/tests"]
MODULE_TEST_SOURCES["module_console/push"] = ["module_console/push_tests", "module_console/push_vectors_tests"]
MODULE_TEST_SOURCES["module_usb/stream/mod"] = ["module_usb/stream/tests", "module_usb/test_io", "module_usb/stream_worker_tests"]
MODULE_TEST_SOURCES["profile_session_panels_inputs/usb"] = ["profile_session_panels_inputs/usb_tests",
    "profile_session_panels_inputs/usb_clock_tests", "profile_session_panels_inputs/can_tests", "profile_session_panels_inputs/test_support"]
MODULE_TEST_SOURCES["transport/duplex/mod"] = ["transport/duplex/tests"]
MODULE_TEST_SOURCES["transport/duplex/sockets"] = ["transport/duplex/tests"]
if os.name == "nt":
    MODULE_TEST_SOURCES["transport/duplex/windows_sockets"] = ["transport/duplex/tests"]
TEST_FILTERS.append("transport::duplex::")
TEST_FILTERS.append("observations::")

def process_monitor_coverage(os_name):
    # Linux keeps a direct regression for its deliberate cfg!(windows)
    # rejection. The accepted approval route is measured by Windows CI.
    if os_name != "nt":
        return [], []
    return ["gateways/process_monitor"], [
        "gateways::tests::process_monitor",
        "gateways::process_monitor::tests::process_monitor_preview_requires_registered_observed_game",
        "gateways::process_monitor::tests::process_monitor_approval_rechecks_client_deadline_and_observed_identity",
    ]


_monitor_modules, _monitor_filters = process_monitor_coverage(os.name)
MODULES.extend(_monitor_modules)
MODULE_TEST_SOURCES.update({module: [] for module in _monitor_modules})
TEST_FILTERS.extend(_monitor_filters)

USB_METADATA_MODULES = ["module_console/metadata/mod", "module_usb/metadata_binding",
    "module_usb/metadata_control", "module_usb_fleet/metadata_observations", "observations/mod"]
MODULES.extend(USB_METADATA_MODULES)
MODULE_TEST_SOURCES["module_console/metadata/mod"] = ["module_console/metadata/tests"]
MODULE_TEST_SOURCES["module_usb/metadata_binding"] = ["module_usb/metadata_binding/tests"]
MODULE_TEST_SOURCES["module_usb/metadata_control"] = ["module_usb/metadata_worker_tests", "module_usb/test_io"]
MODULE_TEST_SOURCES["module_usb_fleet/metadata_observations"] = ["module_usb_fleet/metadata_observations_tests"]
MODULE_TEST_SOURCES["observations/mod"] = ["observations/tests"]


def run(args, root, env=None):
    result = subprocess.run([str(arg) for arg in args], cwd=root, env=env,
                            text=True, encoding="utf-8", stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT)
    if result.returncode:
        # Cargo JSON artifacts can dwarf the useful compiler diagnostics.
        for line in result.stdout.splitlines():
            if line.startswith("{"):
                entry = json.loads(line)
                rendered = entry.get("message", {}).get("rendered")
                if rendered:
                    print(rendered, file=sys.stderr, end="")
            else:
                print(line, file=sys.stderr)
        result.check_returncode()
    return result.stdout


def run_test_filters(binary, filters, root, env, profiles, output, timeout_seconds=300):
    evidence = []
    invocations = []
    logs = []
    for index, test_filter in enumerate(filters):
        # Windows can reuse a PID during this sequential suite. LLVM's %m-%p
        # basename then repeats, so global file counts cannot prove that each
        # invocation wrote evidence. Give every invocation its own empty scope.
        directory = profiles / f"test-{index:03d}"
        directory.mkdir()
        test_env = dict(env, LLVM_PROFILE_FILE=str(directory / "test-%m-%p.profraw"))
        logs.append(f"\n=== {test_filter} ===\n")
        (output / "tests.log").write_text("\n".join(logs), encoding="utf-8")
        print(f"Running native coverage filter: {test_filter}", flush=True)
        try:
            tests = subprocess.run([binary, test_filter, "--test-threads=1"],
                                   cwd=root, env=test_env, text=True, encoding="utf-8",
                                   stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                   timeout=timeout_seconds)
        except subprocess.TimeoutExpired as error:
            partial = error.stdout or ""
            if isinstance(partial, bytes):
                partial = partial.decode("utf-8", errors="replace")
            message = f"Native coverage filter {test_filter!r} timed out after {timeout_seconds:g}s."
            logs.extend([partial, message])
            (output / "tests.log").write_text("\n".join(logs), encoding="utf-8")
            print(partial, file=sys.stderr, end="")
            raise RuntimeError(message) from error
        logs.append(tests.stdout)
        (output / "tests.log").write_text("\n".join(logs), encoding="utf-8")
        if tests.returncode:
            print(tests.stdout, file=sys.stderr, end="")
            tests.check_returncode()
        if re.search(r"(?m)^running 0 tests\r?$", tests.stdout):
            raise RuntimeError(f"USB test filter {test_filter!r} selected no native tests.")
        files = sorted(directory.glob("test-*.profraw"))
        if not files or any(not path.is_file() or path.is_symlink() or path.stat().st_size == 0
                            for path in files):
            raise RuntimeError(
                f"Successful USB test filter {test_filter!r} produced missing or empty "
                f"coverage evidence in {directory}.")
        evidence.extend(files)
        invocations.append({"testFilter": test_filter, "profiles": [
            {"path": str(path.relative_to(output)), "bytes": path.stat().st_size}
            for path in files]})
    return evidence, invocations


def tracked_source_paths(root, measured, focused):
    stream_fixtures = [root / "src-tauri/src/module_console/fixtures/events-push.jsonl",
                       root / "src-tauri/src/module_console/fixtures/module-metadata.jsonl"]
    workspace_boundary = [root / f"src-tauri/src/{name}" for name in
                          ["gateways.rs", "transport.rs", "local_gateway.rs", "mcp_tools.rs",
                           "mcp_tools/catalogue.rs", "mcp_tools/tests.rs"]]
    tracked = [root / f"src-tauri/src/{name}.rs"
               for module in MODULES
               for name in [module, *MODULE_TEST_SOURCES.get(module, [f"{module}_tests"])]]
    tracked.extend(root / f"src-tauri/src/{name}.rs" for name in
                   ["profile_session_overrides", "profile_session_overrides_tests"])
    tracked.extend([root / "src-tauri/src/lib.rs", root / "src-tauri/src/profile_session_host.rs", root / "src-tauri/src/companion/host/mod.rs", root / "src-tauri/src/companion/host/commands.rs", root / "src-tauri/src/companion/host/presentation.rs", root / "src-tauri/src/companion/storage/host_settings.rs", root / "src-tauri/src/stm32.rs", root / "src-tauri/src/pico.rs", root / "src-tauri/src/games.rs", root / "src-tauri/src/game_discovery.rs", root / "src-tauri/src/game_context.rs", root / "src-tauri/src/game_context_runtime.rs", root / "src-tauri/src/profile_session.rs", root / "src-tauri/src/profile_session_stage.rs", root / "src-tauri/src/profile_session_journal.rs", root / "src-tauri/Cargo.toml", root / "src-tauri/Cargo.lock"])
    tracked.extend([Path(__file__).resolve(), root / "scripts/test_module_usb_coverage.py"])
    if sys.platform == "darwin":
        # Keep the ABI contract in source-change evidence without assigning
        # line coverage to declarations that have no executable instructions.
        tracked.append(root / "src-tauri/src/transport/notifications/macos/ffi.rs")
    tracked.extend(root / f"src-tauri/src/{name}.rs" for name in
                   ["profile_session_games", "dcs_profile", "games/profiles/session_read",
                    "games/profiles/session_prepare", "games/profiles/session_delivery",
                    "games/profiles/resources_publication"])
    if not focused or "profile_automatic" in measured or "profile_game_orchestration_runtime" in measured or "profile_companion_retention" in measured or "profile_recovery_transport" in measured:
        # The full gate also pins Manager construction/admission. A focused
        # production-module report is explicitly not whole-Manager evidence.
        tracked.append(root / "src-tauri/src/gateways.rs")
    # Preview semantics depend on the exact portable compiler and signal engine.
    # Record those sources/tests too, so changes during this measurement cannot
    # leave apparently current native-preview evidence behind.
    for crate in ["mapping", "profiles", "virtual-controller"]:
        crate_root = root / "crates" / crate
        tracked.extend(sorted((crate_root / "src").glob("*.rs")))
        tracked.extend([crate_root / "Cargo.toml", crate_root / "Cargo.lock"])
    # Passive companion authoring depends on metadata-only Hub projection and
    # native paired-identity validation, never operator status/session expiry.
    tracked.extend([root / "src-tauri/src/profile_companion_authoring_gateway.rs",
                    root / "crates/companion-service/src/hub.rs",
                    root / "crates/companion-service/src/profile.rs",
                    root / "crates/companion-service/src/profile_owned.rs",
                    root / "crates/companion-service/src/profile/feedback.rs",
                    root / "crates/companion-service/src/profile/confirmed.rs",
                    root / "crates/companion-service/src/profile/confirmed_tests.rs",
                    root / "crates/companion-service/src/hub_feedback.rs",
                    root / "crates/companion-service/src/profile_feedback_async_tests.rs",
                    root / "crates/companion-service/src/publication.rs",
                    root / "crates/companion-service/src/publication/compiled.rs",
                    root / "crates/companion-service/src/hub.rs",
                    root / "crates/companion-service/src/compiled_hub_tests.rs",
                    root / "crates/mapping-host/src/companions.rs",
                    root / "crates/mapping-host/src/companion_native.rs",
                    root / "crates/mapping-host/src/companion_neutral_resume_tests.rs"])
    # Profile hide handoff depends on the exact native owner/journal proof,
    # including restore-only worker admission rather than current hidden state.
    tracked.append(root / "crates/controller-input/src/lib.rs")
    tracked.append(root / "crates/controller-input/src/inventory.rs")
    tracked.extend(root / f"crates/controller-input/src/visibility/{name}.rs" for name in
                   ["mod", "game", "game_tests", "game_handoff_tests", "handoff", "handoff_tests",
                    "journal", "policy", "runtime", "service", "service_tests"])
    tracked.extend([root / "scripts/native_coverage_sources.py", root / "scripts/test_native_coverage_sources.py",
                    root / "scripts/desktop-output-coverage.py"])
    return expand_includes([*tracked, *workspace_boundary, *stream_fixtures])


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, default=root / ".research/module-usb-coverage")
    parser.add_argument("--module", action="append", choices=MODULES,
                        help="Focused local measurement only; CI's default still gates every module.")
    parser.add_argument("--test-filter", action="append",
                        help="Focused local test filter; requires --module. CI runs the complete filter list.")
    args = parser.parse_args()
    if args.test_filter and (not args.module or any(not value.strip() for value in args.test_filter)):
        parser.error("--test-filter requires --module and nonempty filter values")
    measured = args.module or MODULES
    filters = args.test_filter or TEST_FILTERS
    output = args.output_dir.resolve()
    output.mkdir(parents=True, exist_ok=True)
    # Never leave a previous successful summary behind after a failed rerun.
    for name in ["summary.json", "evidence.json", "tests.log"]:
        (output / name).unlink(missing_ok=True)
    tracked = tracked_source_paths(root, measured, bool(args.module))
    initial_stamp = source_stamp(tracked, root)
    profiles = Path(tempfile.mkdtemp(prefix="profiles-", dir=output))
    env = dict(os.environ,
               CARGO_TARGET_DIR=os.environ.get("CARGO_TARGET_DIR", str(output / "target")),
               RUSTFLAGS="-C instrument-coverage",
               LLVM_PROFILE_FILE=str(profiles / "build-%m-%p.profraw"))
    print("Building instrumented native coverage tests", flush=True)
    artifacts = run(["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json",
                     "--manifest-path", root / "src-tauri/Cargo.toml"], root, env)
    binaries = []
    for line in artifacts.splitlines():
        if not line.startswith("{"):
            continue
        entry = json.loads(line)
        if (entry.get("reason") == "compiler-artifact" and entry.get("executable")
                and entry.get("profile", {}).get("test")):
            binaries.append(entry["executable"])
    if len(binaries) != 1:
        raise RuntimeError("Expected one instrumented Cockpit library test executable.")
    binary = profiles / Path(binaries[0]).name
    shutil.copy2(binaries[0], binary)
    binary_hash = hashlib.sha256(binary.read_bytes()).hexdigest()
    evidence, invocations = run_test_filters(binary, filters, root, env, profiles, output)
    final_stamp = source_stamp(tracked, root)
    if initial_stamp != final_stamp:
        changed = [name for name in initial_stamp if initial_stamp[name] != final_stamp[name]]
        raise RuntimeError(f"Sources or tests changed during coverage; rerun on the final files: {changed}")
    sysroot = Path(run(["rustc", "--print", "sysroot"], root).strip())
    host = re.search(r"^host: (.+)$", run(["rustc", "-vV"], root), re.M).group(1)
    suffix = ".exe" if os.name == "nt" else ""
    llvm = sysroot / "lib/rustlib" / host / "bin"
    profile = output / "coverage.profdata"
    run([llvm / f"llvm-profdata{suffix}", "merge", "-sparse", *evidence, "-o", profile], root)
    summary = {}
    for module in measured:
        source = root / f"src-tauri/src/{module}.rs"
        result, annotated = measure_module(source, lambda path: run([
            llvm / f"llvm-cov{suffix}", "show", binary, f"-instr-profile={profile}",
            "-show-line-counts-or-regions", path], root), root)
        (output / f"{module.replace(chr(47), chr(45))}-lines.txt").write_text(annotated, encoding="utf-8")
        summary[module] = result
        print(f"{module}: {result['covered']}/{result['lines']} production lines ({result['percent']:.2f}%)", flush=True)
    (output / "evidence.json").write_text(json.dumps({"sources": final_stamp, "testFilters": filters,
        "testInvocations": invocations,
        "executable": str(binary), "executableSha256": binary_hash, "cargoArtifact": binaries[0],
        "measuredModules": measured, "focused": bool(args.module), "rustc": run(["rustc", "-vV"], root)}, indent=2) + "\n", encoding="utf-8")
    (output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    if any(item["covered"] * 100 < item["lines"] * 71 for item in summary.values()):
        raise SystemExit("Every native USB/inventory/compiler module requires at least 71% production line coverage.")


if __name__ == "__main__":
    main()
