#!/usr/bin/env python3
"""Measure each unified profile module and require at least 71% production line coverage."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from native_coverage_sources import measure_module, production_sources


def coverage_modules(source_dir):
    """Discover ordinary Rust modules, counting include! fragments with their owner."""
    source_dir = source_dir.resolve()
    modules = set()
    fragments = set()
    for path in source_dir.rglob('*.rs'):
        relative = path.relative_to(source_dir)
        if 'tests' in relative.parts or path.name == 'tests.rs' or path.stem.endswith('_tests'):
            continue
        sources = production_sources(path)
        if path in sources:
            modules.add(path)
        fragments.update(child for child in sources if child != path)
    roots = sorted(modules - fragments)
    if not roots:
        raise RuntimeError(f'No production profiles modules found in {source_dir}')
    return roots


def run(args, root, env=None, log=None):
    result = subprocess.run([str(arg) for arg in args], cwd=root, env=env,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                            text=True, encoding="utf-8")
    if log is not None:
        log.write_text(result.stdout + result.stderr, encoding='utf-8')
    if result.returncode:
        print(result.stdout + result.stderr, file=sys.stderr, flush=True)
        result.check_returncode()
    elif result.stderr:
        print(result.stderr, file=sys.stderr, end='', flush=True)
    return result.stdout


def main():
    root = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output-dir', type=Path, default=root / '.research/profiles-coverage')
    args = parser.parse_args()
    output = args.output_dir.resolve()
    output.mkdir(parents=True, exist_ok=True)
    profiles = Path(tempfile.mkdtemp(prefix='profiles-', dir=output))
    env = dict(os.environ, CARGO_TARGET_DIR=str(output / 'target'), RUSTFLAGS='-C instrument-coverage',
               LLVM_PROFILE_FILE=str(profiles / '%m-%p.profraw'))
    artifacts = run(['cargo', 'test', '--locked', '--lib', '--no-run', '--message-format=json',
                     '--manifest-path', root / 'crates/profiles/Cargo.toml'], root, env)
    binaries = [entry['executable'] for line in artifacts.splitlines()
                if (entry := json.loads(line)).get('reason') == 'compiler-artifact'
                and entry.get('executable') and entry.get('profile', {}).get('test')]
    if len(binaries) != 1:
        raise RuntimeError('Expected one profiles library test executable.')
    run([binaries[0]], root, env, output / 'tests.log')
    sysroot = Path(run(['rustc', '--print', 'sysroot'], root).strip())
    host = re.search(r'^host: (.+)$', run(['rustc', '-vV'], root), re.M).group(1)
    suffix = '.exe' if os.name == 'nt' else ''
    llvm = sysroot / 'lib/rustlib' / host / 'bin'
    profile = output / 'coverage.profdata'
    run([llvm / f'llvm-profdata{suffix}', 'merge', '-sparse', *profiles.glob('*.profraw'), '-o', profile], root)
    sources = coverage_modules(root / 'crates/profiles/src')
    summary = {}
    for source in sources:
        result, annotated = measure_module(source, lambda path: run([
            llvm / f'llvm-cov{suffix}', 'show', binaries[0], f'-instr-profile={profile}',
            '-show-line-counts-or-regions', path], root), root)
        name = str(source.relative_to(root / 'crates/profiles/src'))
        (output / (name.replace('\\', '-').replace('/', '-') + '-lines.txt')).write_text(annotated, encoding='utf-8')
        summary[name] = result
        print(f"{name}: {result['covered']}/{result['lines']} production lines ({result['percent']:.2f}%)", flush=True)
    (output / 'summary.json').write_text(json.dumps(summary, indent=2) + '\n', encoding='utf-8')
    if any(item['percent'] < 71 for item in summary.values()):
        raise SystemExit('Each profiles module must meet 71% production line coverage.')


if __name__ == '__main__':
    main()
