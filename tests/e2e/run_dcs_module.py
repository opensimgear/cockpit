#!/usr/bin/env python3
"""Build pinned production C nodes and run the composed DCS/profile/module proof."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys

sys.dont_write_bytecode = True
from bootstrap import Dependencies, command, source_arguments

TEST = (
    'gateways::dcs_module_fixture::'
    'dcs_altitude_drives_production_c_module_setter_and_withdraws_on_frozen_exports'
)

def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        '--source', action='append', default=[],
        help='Local Git mirror NAME=PATH; check out the committed dependency pin',
    )
    parser.add_argument('--output-dir', type=Path)
    parser.add_argument('--prepared-manifest', type=Path, help='Reuse the standard firmware E2E runner builds')
    parser.add_argument('--cargo-target-dir', type=Path, help='Reuse an existing native Cargo artifact directory')
    parser.add_argument('--state-root', type=Path, help='Private POSIX filesystem for WSL runtime state; copy evidence to output-dir')
    parser.add_argument('--sanitize', action='store_true')
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    if args.prepared_manifest:
        prepared = json.loads(args.prepared_manifest.read_text())
        out = Path(prepared['artifacts']).resolve() / 'dcs-module'
        build = args.prepared_manifest.resolve().parent / 'build'
        dependency_receipt = args.prepared_manifest.resolve().parent / 'resolved-dependencies.json'
        gateway_binary = Path(prepared['gatewayBinary'])
        device = Path(prepared['deviceRepository'])
        device_build = Path(prepared['deviceBuild'])
    else:
        if not args.output_dir:
            parser.error('Choose --output-dir or --prepared-manifest')
        out = args.output_dir.resolve()
        dependency_receipt = out / 'resolved-dependencies.json'
        dependencies = Dependencies(root, source_arguments(args.source), out)
        gateway = dependencies.acquire('device-gateway', dependencies.manifest['device-gateway']['ref'])
        device = dependencies.acquire('device-template', dependencies.manifest['device-template']['ref'])
        common = dependencies.common(gateway, device)
        build = out / 'build'
        for name, repo in [('device-gateway', gateway), ('device-template', device)]:
            command([
                sys.executable, repo / 'simulation/build.py', '--common-source', common,
                '--output-dir', build / name,
                *(['--sanitize'] if args.sanitize else []),
            ])
        gateway_binary = build / 'device-gateway/osg-gateway-sim'
        device_build = build / 'device-template'
    out.mkdir(parents=True, exist_ok=True)
    target = args.cargo_target_dir.resolve() if args.cargo_target_dir else build / 'cockpit'
    environment = dict(os.environ, CARGO_TARGET_DIR=str(target), TMPDIR=str(out / 'tmp'))
    Path(environment['TMPDIR']).mkdir(parents=True, exist_ok=True)
    cargo = [
        'cargo', 'test', '--locked', '--manifest-path', str(root / 'src-tauri/Cargo.toml'),
        '--lib', '--no-run', '--message-format=json',
    ]
    with (out / 'build.log').open('w') as log:
        result = subprocess.run(cargo, env=environment, text=True, stdout=subprocess.PIPE, stderr=log)
    (out / 'cargo-artifacts.jsonl').write_text(result.stdout)
    if result.returncode:
        with (out / 'build.log').open('a') as log:
            for line in result.stdout.splitlines():
                if line.startswith('{'):
                    message = json.loads(line).get('message', {})
                    if message.get('rendered'):
                        log.write(message['rendered'])
        raise RuntimeError(f'Native test compilation failed; inspect {out / "build.log"}')
    artifacts = [json.loads(line) for line in result.stdout.splitlines() if line.startswith('{')]
    executable = next(
        Path(row['executable']) for row in artifacts
        if row.get('reason') == 'compiler-artifact'
        and row.get('target', {}).get('name') == 'osg_cockpit'
        and row.get('profile', {}).get('test') and row.get('executable')
    )
    run = out / ('run-' + os.urandom(8).hex())
    run.mkdir(parents=True, exist_ok=False)
    state = args.state_root.resolve() / run.name if args.state_root else run
    state.mkdir(parents=True, exist_ok=True, mode=0o700)
    manifest = {
        'gatewayBinary': str(gateway_binary), 'deviceRepository': str(device),
        'deviceBuild': str(device_build), 'python': sys.executable, 'artifacts': str(state),
    }
    path = out / 'launch.json'
    path.write_text(json.dumps(manifest, indent=2) + '\n')
    environment.update(
        OSG_DCS_MODULE_E2E_MANIFEST=str(path), OSG_LOCAL_GATEWAYS_ONLY='1',
        OSG_SIMULATION_NAMESPACE='dcs-module-' + os.urandom(8).hex(),
        OSG_DCS_BIOS_CONFIG=str(state / 'anchor.json'),
        OSG_GAMES_CONFIG=str(state / 'games-anchor.json'),
    )
    inputs = [
        root / 'tests/e2e/run_dcs_module.py', root / 'tests/e2e/dcs-module-fixture.rs',
        root / 'tests/e2e/dcs-module-support.rs',
        root / 'tests/fixtures/dcs-bios/CommonData-altitude.json',
        root / 'src-tauri/Cargo.lock', executable, gateway_binary,
        device_build / 'osg-device-sim',
    ]
    receipt = {
        'test': TEST, 'protocolFixture': True, 'actualGame': False, 'hardware': False,
        'run': str(run),
        'stateDirectory': str(state),
        'sha256': {str(p): hashlib.sha256(p.read_bytes()).hexdigest() for p in inputs},
        'resolvedDependencies': json.loads(dependency_receipt.read_text()),
    }
    with (out / 'tests.log').open('w') as log:
        result = subprocess.run(
            [executable, '--ignored', '--exact', TEST, '--nocapture'],
            env=environment, stdout=log, stderr=subprocess.STDOUT,
        )
    receipt['exitCode'] = result.returncode
    if state != run:
        shutil.copytree(state, run, dirs_exist_ok=True)
    shutil.copyfile(out / 'tests.log', run / 'native-test.log')
    (out / 'receipt.json').write_text(json.dumps(receipt, indent=2) + '\n')
    (run / 'receipt.json').write_text(json.dumps(receipt, indent=2) + '\n')
    output = (out / 'tests.log').read_text()
    print(output)
    if result.returncode == 0 and 'test result: ok. 1 passed;' not in output:
        raise RuntimeError('The exact composed test did not execute once')
    raise SystemExit(result.returncode)

if __name__ == '__main__':
    main()
