#!/usr/bin/env python3
"""Private WSS test host or one transparent loopback connection inside the Linux VM."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import sys
import tempfile
import threading
import traceback


def relay(port):
    with socket.create_connection(('127.0.0.1', port)) as stream:
        def upload():
            try:
                while data := os.read(0, 65536):
                    stream.sendall(data)
                stream.shutdown(socket.SHUT_WR)
            except OSError:
                pass  # The client may have closed while its data was being forwarded.

        threading.Thread(target=upload, daemon=True).start()
        while data := stream.recv(65536):
            sys.stdout.buffer.write(data)
            sys.stdout.buffer.flush()


def reply(**fields):
    print(json.dumps(fields), flush=True)


def run(args, home):
    root = Path(__file__).resolve().parents[2]
    # The fresh D-Bus session and runtime directory keep the credential store
    # separate from both the developer's desktop and concurrent test services.
    os.environ.update(HOME=str(home), OSG_LOCAL_GATEWAYS_ONLY='1', OSG_ACCEPTANCE_ROOT=str(root))
    for key in ('XDG_RUNTIME_DIR', 'XDG_DATA_HOME', 'XDG_CONFIG_HOME'):
        path = home / key
        path.mkdir(mode=0o700)
        os.environ[key] = str(path)
    subprocess.run(['gnome-keyring-daemon', '--unlock', '--components=secrets'],
                   input=secrets.token_hex().encode(), stdout=subprocess.DEVNULL, check=True)
    spec = importlib.util.spec_from_file_location('companion', root / 'scripts/companion-mapping-acceptance.py')
    companion = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(companion)
    publication = json.loads((root / 'scripts/fixtures/compiled-flight-publication.json').read_text())
    server = companion.mapping.Service(args.service.resolve(), home)
    instance = 'mobile-flight'
    owner = model = None

    def call(command, **fields):
        return companion.operator(server, 'companion_' + command, **fields)

    try:
        call('enable', address='127.0.0.1', advertisedHost='127.0.0.1', port=args.port, discovery=False)
        companion.publish(server, publication)
        reply(ready=True)
        for line in sys.stdin:
            command = line.strip()
            if command == 'exit':
                break
            if command == 'peers':
                from mobile_peers import qualify
                qualify(server, companion, publication, call, reply)
                return
            if command == 'offer':
                offer = call('pair_offer', kind='mobile')['pairing']
                reply(code=offer['code'], endpoint=json.loads(offer['manualPayload'])['endpoint'])
                continue
            if command in ('assign', 'revoke'):
                client, = call('status')['host']['clients']
                extra = dict(instanceId=instance, publicationHash=publication['publicationHash'])
                call(command, companionId=client['companionId'], **(extra if command == 'assign' else {}))
            elif command == 'apply':
                document, assignments, models = companion.companion_profile(server, [(instance, publication)])
                model = models[instance]
                saved = companion.mapping.save(server, document, assignments)
                # Apply retires the old lease and waits for a new mobile baseline.
                # Return control to the UI driver while the service waits for Connect.
                reply(pending=True)
                owner = companion.mapping.apply(server, saved)
                continue
            elif command == 'baseline':
                reply(neutral=companion.exact_readings(server, owner, model, companion.expected_baseline(publication)))
                continue
            elif command == 'touch':
                reply(accepted=companion.exact_readings(server, owner, model,
                                                        dict(button=True, axis=companion.axis_value(0.75))))
                continue
            elif command == 'detached':
                reply(detached=all(companion.reading(server, owner, node)['status'] != 'known'
                                   for node in model['nodes'].values()))
                continue
            elif command == 'stop':
                server.profiles('profile_stop')
                owner = model = None
            elif command != 'status':
                raise ValueError('Unexpected fixture command')
            status = call('status')['host']
            reply(clients=[dict(kind=c.get('kind'), connected=c.get('connected')) for c in status['clients']],
                  instances=[dict(armed=i.get('armed'), connected=i.get('connected')) for i in status['instances']])
    except Exception as error:
        # Report the failing stage without logging command payloads or credentials.
        trace = traceback.extract_tb(error.__traceback__)
        print('Fixture stopped at', ' / '.join(f'{step.name}@{step.lineno}' for step in trace),
              type(error).__name__, file=sys.stderr)
        raise
    finally:
        try:
            if owner is not None:
                server.profiles('profile_stop')
            call('disable')
        finally:
            server.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--port', required=True, type=int)
    parser.add_argument('--relay', action='store_true')
    parser.add_argument('--service', type=Path)
    parser.add_argument('--scratch', type=Path)
    args = parser.parse_args()
    if args.relay:
        relay(args.port)
    else:
        if not args.service or not args.scratch or '.research' not in args.scratch.resolve().parts:
            parser.error('Supply a Linux service binary and a scratch directory inside .research.')
        with tempfile.TemporaryDirectory(prefix='companion-mobile-', dir=args.scratch.resolve()) as directory:
            run(args, Path(directory))


if __name__ == '__main__':
    try:
        main()
    except Exception as error:
        # Never include a pairing offer or a service response in test logs.
        sys.exit(f'Loopback fixture failed ({type(error).__name__})')
