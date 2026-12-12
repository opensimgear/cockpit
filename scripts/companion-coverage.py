#!/usr/bin/env python3
"""Gate Windows companion transport, trust and local operator modules at 71% line coverage."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
from native_coverage_sources import measure_module


def run(arguments, root, environment=None):
    result = subprocess.run([str(item) for item in arguments], cwd=root, env=environment,
                            text=True, encoding="utf-8", stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    if result.returncode:
        print(result.stdout, end="", file=sys.stderr)
        print(result.stderr, end="", file=sys.stderr)
        raise subprocess.CalledProcessError(result.returncode, arguments)
    return result.stdout


SERVICE_MODULES = (
    "lib", "sources", "persistence", "publication", "feedback", "hub", "hub_display",
    "profile", "profile_owned", "hub_feedback", "hub_assignments", "tls", "server", "client",
    "persistence/sqlite", "hub_retirement", "browser", "profile/feedback", "profile/confirmed",
    "server/listener", "hub_deadlines", "hub_pairing_approval", "hub_revocation",
    "hub_assignment_change", "server/pairing_socket", "pairing_subscription", "server/connections",
    "server/deadline_io", "server/socket_io", "client/io", "client_feedback", "client_presence",
    "client_cache/mod", "client/cache_validation", "host_content/mod", "host_content/selection",
    "host_content/prune", "persistence/sqlite_host", "publication/compiled",
    "publication/compiled/artifact", "publication/compiled/behavior", "publication/compiled/text",
    "publication/widget_source", "publication/widget_source_text", "publication/widget_design",
    "publication/widget_design/helpers", "hub_usb_forget", "hub_pairing_offer",
)
SERIAL_MODULES = (
    "boot_wait", "wire", "pairing", "flash_approval", "forget_approval", "provision_approval",
)
COMPANION_TOOLS = ("mcp_tools/companion_controls", "mcp_tools/companion_catalogue")
DESKTOP_MODULES = (
    "companion/host/mod", "companion/host/commands", "companion/host/presentation",
    "companion/storage/host_settings", "mcp_tools/host_settings", "companion/storage/panels",
    "local_firmware", "companion/storage/widgets", "companion/storage/workspace",
    "companion/storage/workspace_validation", "mcp_tools/workspace", *COMPANION_TOOLS,
)


def module_sources(crate, modules):
    """Reject duplicate report rows before compiling any test binary."""
    sources = {}
    for module in modules:
        source = crate / "src" / f"{module}.rs"
        if source in sources:
            raise ValueError(f"Duplicate companion coverage module: {source}")
        sources[source] = None
    return list(sources)


def coverage_targets(root, *, service_only=False, desktop_only=False, companion_tools_only=False):
    desktop = root / "src-tauri"
    if companion_tools_only:
        return [("desktop", desktop / "Cargo.toml", "mcp_tools::companion_controls",
                 module_sources(desktop, COMPANION_TOOLS))]
    targets = []
    if not desktop_only:
        for name, modules in (("service", SERVICE_MODULES), ("serial", SERIAL_MODULES)):
            crate = root / "crates" / f"companion-{name}"
            targets.append((name, crate / "Cargo.toml", "", module_sources(crate, modules)))
    if not service_only:
        # Profile publication, authoring and lifecycle tests call this host from
        # other modules. Measure those real integrations as well as its unit tests.
        targets.append(("desktop", desktop / "Cargo.toml", "", module_sources(desktop, DESKTOP_MODULES)))
    return targets


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output-dir", type=Path, default=root / ".research/companion-coverage")
    parser.add_argument("--service-only", action="store_true", help="Measure the portable crate without desktop IPC")
    parser.add_argument("--desktop-only", action="store_true", help="Measure only native desktop operators")
    parser.add_argument("--companion-tools-only", action="store_true", help="Measure typed MCP companion tools with their native integration tests")
    parser.add_argument("--test-threads", type=int, choices=range(1,33), help="Bound native regression concurrency")
    options = parser.parse_args()
    if options.desktop_only and options.service_only:
        parser.error("Choose either desktop-only or service-only")
    try:
        targets = coverage_targets(root, service_only=options.service_only,
                                   desktop_only=options.desktop_only,
                                   companion_tools_only=options.companion_tools_only)
    except ValueError as error:
        parser.error(str(error))
    output = options.output_dir.resolve()
    output.mkdir(parents=True, exist_ok=True)
    profiles = Path(tempfile.mkdtemp(prefix="profiles-", dir=output))
    environment = dict(os.environ, CARGO_TARGET_DIR=os.environ.get("CARGO_TARGET_DIR", str(output / "target")),
                       RUSTFLAGS="-C instrument-coverage", LLVM_PROFILE_FILE=str(profiles / "build-%m-%p.profraw"))
    suffix = ".exe" if os.name == "nt" else ""
    sysroot = Path(run(["rustc", "--print", "sysroot"], root).strip())
    host = re.search(r"^host: (.+)$", run(["rustc", "-vV"], root), re.M).group(1)
    llvm = sysroot / "lib/rustlib" / host / "bin"
    for tool in ["llvm-profdata", "llvm-cov"]:
        if not (llvm / f"{tool}{suffix}").exists():
            raise SystemExit("Install llvm-tools-preview for the pinned Rust toolchain.")
    summary = {}
    for name, manifest, selection, sources in targets:
        artifacts = run(["cargo", "test", "--locked", "--lib", "--no-run", "--message-format=json", "--manifest-path", manifest], root, environment)
        binaries = [item["executable"] for line in artifacts.splitlines()
                    if (item := json.loads(line)).get("reason") == "compiler-artifact"
                    and item.get("executable") and item.get("profile", {}).get("test")]
        if len(binaries) != 1:
            raise RuntimeError(f"Expected one {name} library test executable.")
        test_environment = dict(environment, LLVM_PROFILE_FILE=str(profiles / f"{name}-%m-%p.profraw"))
        arguments = [binaries[0], *([selection] if selection else []),
                     *([f"--test-threads={options.test_threads}"] if options.test_threads else [])]
        log_path = output / f"{name}-tests.log"
        with log_path.open("w", encoding="utf-8") as log:
            tests = subprocess.Popen(arguments, cwd=root, env=test_environment, text=True, encoding="utf-8",
                                     stdout=log, stderr=subprocess.STDOUT)
            tests.wait()
        if tests.returncode:
            print(log_path.read_text(encoding="utf-8"), flush=True)
            raise subprocess.CalledProcessError(tests.returncode, arguments)
        raw_profiles = list(profiles.glob(f"{name}-*-{tests.pid}.profraw"))
        if not raw_profiles:
            raise RuntimeError(f"The {name} process produced no coverage evidence.")
        merged = output / f"{name}.profdata"
        run([llvm / f"llvm-profdata{suffix}", "merge", "-sparse", *raw_profiles, "-o", merged], root)
        for source in sources:
            result, annotation = measure_module(source, lambda path: run([
                llvm / f"llvm-cov{suffix}", "show", binaries[0], f"-instr-profile={merged}",
                "-show-line-counts-or-regions", path], root), root)
            relative = source.relative_to(root).as_posix()
            annotation_name = relative.replace("/", "-")
            (output / f"{name}-{annotation_name}-lines.txt").write_text(annotation, encoding="utf-8")
            key = f"{name}/{relative}"
            summary[key] = result
            print(f"{key}: {result['covered']}/{result['lines']} production lines ({result['percent']:.2f}%)", flush=True)
    (output / "summary.json").write_text(json.dumps(summary, indent=2) + "\n", encoding="utf-8")
    if any(item["percent"] < 71 for item in summary.values()):
        raise SystemExit("Each companion production module must meet 71% line coverage.")


if __name__ == "__main__":
    main()
