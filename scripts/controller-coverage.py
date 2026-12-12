#!/usr/bin/env python3
"""Measure each native controller module and require at least 71% production line coverage."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from native_coverage_sources import measure_module


def run(args, root, env=None):
    return subprocess.check_output([str(arg) for arg in args], cwd=root, env=env, text=True, encoding="utf-8")


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-dir', type=Path, default=root / '.research/controller-coverage')
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True, exist_ok=True)
    profiles = Path(tempfile.mkdtemp(prefix='profiles-', dir=output))
    env = dict(os.environ, CARGO_TARGET_DIR=str(output / 'target'), RUSTFLAGS='-C instrument-coverage',
               LLVM_PROFILE_FILE=str(profiles / '%m-%p.profraw'))
    artifacts = run(['cargo', 'test', '--locked', '--lib', '--no-run', '--message-format=json',
                     '--manifest-path', root / 'crates/controller-input/Cargo.toml'], root, env)
    binaries = [entry['executable'] for line in artifacts.splitlines()
                if (entry := json.loads(line)).get('reason') == 'compiler-artifact'
                and entry.get('executable') and entry.get('profile', {}).get('test')]
    if len(binaries) != 1:
        raise RuntimeError('Expected one controller library test executable.')
    # Native fork/namespace probes briefly inherit process-wide advisory locks.
    # Keep independent lock fixtures out of that fork window; worker concurrency
    # and competing-owner behavior are exercised explicitly within their tests.
    tests = subprocess.run([binaries[0], '--test-threads=1'], cwd=root, env=env,
                           text=True, encoding='utf-8', stdout=subprocess.PIPE,
                           stderr=subprocess.STDOUT)
    (output / 'tests.log').write_text(tests.stdout, encoding='utf-8')
    if tests.returncode:
        print(tests.stdout, flush=True)
        tests.check_returncode()
    sysroot = Path(run(['rustc', '--print', 'sysroot'], root).strip())
    host = re.search(r'^host: (.+)$', run(['rustc', '-vV'], root), re.M).group(1)
    suffix = '.exe' if os.name == 'nt' else ''
    llvm = sysroot / 'lib/rustlib' / host / 'bin'
    profile = output / 'coverage.profdata'
    run([llvm / f'llvm-profdata{suffix}', 'merge', '-sparse', *profiles.glob('*.profraw'), '-o', profile], root)
    sources = [root / 'crates/controller-input/src/lib.rs', root / 'crates/controller-input/src/registry.rs']
    sources.append(root / 'crates/controller-input/src/cached_sources.rs')
    # Keep each extracted production module individually accountable; tests are
    # excluded rather than allowed to dilute the per-module coverage floor.
    sources.extend(path for path in sorted((root / 'crates/controller-input/src/registry').rglob('*.rs'))
                   if not any('test' in part for part in path.relative_to(root / 'crates/controller-input/src/registry').parts))
    sources.append(root / 'crates/controller-input/src/inventory.rs')
    if os.name == 'nt':
        sources.append(root / 'crates/controller-input/src/windows.rs')
        for name in ['windows_inventory', 'windows_receive', 'windows_caps']:
            folder = root / 'crates/controller-input/src' / name
            sources.append(folder.with_suffix('.rs'))
            sources.extend(path for path in sorted(folder.rglob('*.rs'))
                           if not any('test' in part for part in path.relative_to(folder).parts))
        sources.extend(path for path in sorted((root / 'crates/controller-input/src/windows').rglob('*.rs'))
                       if not any('test' in part for part in path.relative_to(root / 'crates/controller-input/src/windows').parts))
    folder = root / 'crates/controller-input/src/vjoy_debug'
    sources.append(folder.with_suffix('.rs'))
    sources.extend(path for path in sorted(folder.rglob('*.rs'))
                   if not any('test' in part for part in path.relative_to(folder).parts)
                   and (os.name == 'nt' or path.relative_to(folder).parts[0] not in ('sdk.rs', 'sdk')))
    sources.append(root / 'crates/controller-input/src/capture.rs')
    sources.append(root / 'crates/controller-input/src/stream.rs')
    sources.append(root / 'crates/controller-input/src/stream/clock.rs')
    if sys.platform.startswith('linux'):
        sources.append(root / 'crates/controller-input/src/linux.rs')
        folder = root / 'crates/controller-input/src/linux_hid'
        sources.extend(path for path in sorted(folder.rglob('*.rs'))
                       if not any('test' in part for part in path.relative_to(folder).parts))
    if os.name == 'nt' or sys.platform.startswith('linux') or sys.platform == 'darwin':
        folder = root / 'crates/controller-input/src/hid'
        sources.append(folder.with_suffix('.rs'))
        sources.extend(path for path in sorted(folder.rglob('*.rs'))
                       if not any('test' in part for part in path.relative_to(folder).parts)
                       and (os.name == 'nt' or path.name != 'native.rs'))
        mac = root / 'crates/controller-input/src/macos_hid'
        sources.extend([mac / 'receiver.rs', mac / 'receiver/get_worker.rs', mac / 'inventory/policy.rs'])
    if sys.platform == 'darwin':
        sources.append(root / 'crates/controller-input/src/macos.rs')
    sources.extend(root / f'crates/controller-input/src/visibility/{name}.rs' for name in ['capabilities', 'suppression', 'policy', 'journal', 'wire', 'settings', 'self_access', 'session', 'runtime', 'service', 'routing', 'game', 'handoff'])
    sources.extend(root / f'crates/controller-input/src/visibility/{name}.rs' for name in ['launch', 'launch_plan'])
    sources.extend(root / f'crates/controller-input/src/visibility/runtime/{name}.rs' for name in ['capture', 'handoff'])
    if sys.platform.startswith('linux'):
        sources.append(root / 'crates/controller-input/src/visibility/launch_linux.rs')
    if os.name == 'nt':
        sources.append(root / 'crates/controller-input/src/visibility/windows.rs')
        sources.append(root / 'crates/controller-input/src/visibility/windows/policy_watch.rs')
    summary = {}
    for source in sources:
        result, annotated = measure_module(source, lambda path: run([
            llvm / f'llvm-cov{suffix}', 'show', binaries[0], f'-instr-profile={profile}',
            '-show-line-counts-or-regions', path], root), root)
        name = str(source.relative_to(root / 'crates/controller-input/src'))
        (output / (name.replace('\\', '-').replace('/', '-') + '-lines.txt')).write_text(annotated, encoding='utf-8')
        summary[name] = result
        print(f"{name}: {result['covered']}/{result['lines']} production lines ({result['percent']:.2f}%)", flush=True)
    (output / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n', encoding='utf-8')
    if any(item['percent'] < 71 for item in summary.values()):
        raise SystemExit('Each controller module must meet 71% production line coverage.')


if __name__ == '__main__':
    main()
