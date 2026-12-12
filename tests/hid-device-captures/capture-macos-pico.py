#!/usr/bin/env python3
"""Relay a VM qualification run to one macOS IOHID service and its Pico CDC port."""
import argparse
import contextlib
import fcntl
import json
import os
import re
import select
import signal
import subprocess
import termios
import time
import tty

PRODUCT = 'OpenSimGear Pico Debug Gateway'
INPUTS = {'shifter': ('contact', 1), 'pedals': ('axis', 4095)}


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def identify(probe):
    rows = json.loads(subprocess.check_output([probe, '--list']))['devices']
    device, = [d for d in rows if d.get('vendorId') == 0xcafe and d.get('productId') == 0x4010
               and d.get('product') == PRODUCT and d.get('transport') == 'USB']
    # Select the CDC callout only under this same, unique USB device.
    tree = subprocess.check_output(['ioreg', '-r', '-n', PRODUCT, '-l', '-w0'], text=True)
    require(tree.count('<class IOUSBHostDevice,') == 1 and
            f'id {int(device["registryEntryId"]):#x},' in tree, 'Ambiguous USB identity')
    port, = re.findall(r'"IOCalloutDevice" = "(/dev/cu\.usbmodem[A-Za-z0-9]+)"', tree)
    serial, = set(re.findall(r'"USB Serial Number" = "(OSG-PICO-[0-9A-Fa-f]{16})"', tree))
    hid = tree.split(f'id {int(device["registryEntryId"]):#x},', 1)[1]
    # Discovery clients can exist without consuming any events. Fail closed
    # on seized devices, non-idle queues or any report I/O by a HID client.
    for client in hid.split('<class IOHIDLibUserClient,')[1:]:
        state = next((line for line in client.splitlines() if '"DebugState"' in line), '')
        require(all(field in state for field in ('"ClientSeized"=No', '"GetReportCnt"=0,',
                                                '"SetReportCnt"=0,', '"EventQueueMap"=')) and
                re.findall(r'"head"=(\d+)', state) == re.findall(r'"tail"=(\d+)', state) and
                not re.search(r'"(numEntries|EnqueueErrorCount)"=[1-9]', state),
                'Pico HID is in use')
    busy = subprocess.run(['lsof', port, port.replace('/cu.', '/tty.')], capture_output=True)
    require(busy.returncode == 1 and not busy.stdout and not busy.stderr, 'Cannot confirm an idle Pico port')
    return port, serial, json.loads(subprocess.check_output([probe, '--registry-id', device['registryEntryId']]))


@contextlib.contextmanager
def pico(port, serial):
    fd = os.open(port, os.O_RDWR | os.O_NOCTTY | os.O_NONBLOCK)
    try:
        fcntl.ioctl(fd, termios.TIOCEXCL)
        previous = termios.tcgetattr(fd)
        tty.setraw(fd)
        attrs = termios.tcgetattr(fd)
        attrs[4] = attrs[5] = termios.B115200
        termios.tcsetattr(fd, termios.TCSANOW, attrs)

        def exchange(line):
            data = (line + '\n').encode()
            require(os.write(fd, data) == len(data), 'Short Pico command')
            buf = bytearray()
            end = time.monotonic() + 2
            while b'\n' not in buf:
                require(len(buf) <= 32768 and select.select([fd], [], [], max(0, end-time.monotonic()))[0],
                        'Missing or oversized Pico reply')
                block = os.read(fd, 32768)
                require(block, 'Pico disconnected')
                buf.extend(block)
            return buf.decode().strip()

        fields = dict(item.split('=', 1) for item in exchange('hello').split())
        require(fields['serial'] == serial and fields['gatewayType'] == 'pico-debug-gateway' and
                fields['protocol'] == '3' and fields['debug'] == '1', 'Wrong Pico debug identity')
        epoch = int(fields['epoch'])
        seq = 0

        def issue(body):
            nonlocal seq
            seq += 1
            resp = json.loads(exchange(f'debug {seq} {epoch} {body}'))
            state = resp['state']
            require(resp['ok'] and resp['id'] == seq and state['epoch'] == epoch and
                    state['serial'] == serial and not state['layoutPending'], 'Pico session changed')
            return state['modules'], resp['debug']['devices']

        modules, devices = issue('- 0 describe')
        targets = {}
        for preset in INPUTS:
            device, = [d for d in devices if d['preset'] == preset]
            module, = [m for m in modules if m['identity'] == device['id']]
            require(re.fullmatch('[a-f0-9]{32}', device['id']) and device['boot'] == module['boot'] and
                    module['online'] and module['published'] and not module['directUsb'] and
                    not device['contacts'] and not any(device['axes']), 'Non-neutral or unpublished device')
            targets[preset] = (device['id'], int(device['boot']), module['reportId'])
        active = set()

        def apply(preset, value):
            op, maximum = INPUTS[preset]
            require(type(value) is int and value in (0, maximum), 'Unexpected stimulus')
            identity, boot, _ = targets[preset]
            active.add(preset)
            _, snapshot = issue(f'{identity} {boot} {op} 0 {value}')
            d, = [d for d in snapshot if d['id'] == identity and d['boot'] == boot]
            observed = int(0 in d['contacts']) if op == 'contact' else d['axes'][0]
            require(observed == value, 'Pico rejected temporary input')
            if not value:
                active.remove(preset)

        try:
            yield apply, {key: value[2] for key, value in targets.items()}
        finally:
            # One release failure must not prevent release of another control.
            with contextlib.ExitStack() as cleanup:
                for preset in tuple(active):
                    cleanup.callback(apply, preset, 0)
    finally:
        try:
            if 'previous' in locals():
                termios.tcsetattr(fd, termios.TCSANOW, previous)
        finally:
            os.close(fd)


@contextlib.contextmanager
def child(command):
    with subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          text=True, bufsize=1) as process:
        try:
            yield process
            process.stdin.close()
            require(process.wait(timeout=5) == 0, 'Fixture process failed')
        finally:
            if process.poll() is None:
                process.kill()


def send(process, value):
    process.stdin.write(json.dumps(value, separators=(',', ':')) + '\n')
    process.stdin.flush()


def qualify(args):
    port, serial, probe = identify(args.probe)
    with child([args.reader, probe['device']['registryEntryId']]) as reader, child(args.driver) as driver:
        metadata = json.loads(reader.stdout.readline())
        for row in metadata.values():
            require(row.pop('serial') == serial, 'HID and serial identities differ')
        with pico(port, serial) as (apply, ids):
            send(driver, dict(metadata, probe=probe, reportIds=ids))
            for _ in range(256):
                line = driver.stdout.readline(8193)
                require(line and line.endswith('\n') and len(line) <= 8192, 'Missing or oversized driver frame')
                request = json.loads(line)
                if 'done' in request:
                    return request['done']
                if 'preset' in request:
                    apply(request['preset'], request['value'])
                    send(driver, {'ok': True})
                else:
                    send(reader, request)
                    send(driver, json.loads(reader.stdout.readline()))
            raise RuntimeError('Fixture command budget exhausted')


def timeout(*_):
    raise TimeoutError('Pico qualification timed out')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--probe', required=True)
    parser.add_argument('--reader', required=True)
    parser.add_argument('--exercise-inputs', action='store_true', required=True)
    parser.add_argument('driver', nargs='+')
    signal.signal(signal.SIGALRM, timeout)
    signal.alarm(30)
    print(json.dumps(qualify(parser.parse_args())))
