#!/usr/bin/env python3
"""A single, fixed USB/IP joystick on a private pair of kernel sockets."""
from contextlib import ExitStack
from pathlib import Path
import hashlib
import fcntl
import json
import os
import pwd
import re
import select
import signal
import socket
import stat
import struct
import subprocess
import sys
import tempfile
import time

ROOT = Path.cwd()
SCRIPT = Path(__file__).resolve()
MARKER = ROOT / ".dedicated-test-guest"
VUDC = Path("/sys/devices/platform/usbip-vudc.0")
VHCI = Path("/sys/devices/platform/vhci_hcd.0")
GADGET = Path("/sys/kernel/config/usb_gadget/osg-h9")
DEVICE = Path("/dev/hidg0")
DIGEST = "2caebdc4c33e94eaba07aedb7b95e79115f9d78d75dca166dae391bd70036c1a"


def require(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def until(find, why, seconds=5):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        value = find()
        if value:
            return value
        time.sleep(0.06)
    raise RuntimeError(why)


def cmd(*args):
    subprocess.run(args, check=True)


def validate_guest():
    require(socket.gethostname() == "lima-osghid", "Wrong guest")
    cmd("systemd-detect-virt", "--vm", "--quiet")
    guard = MARKER.lstat()
    uid = os.getuid() or int(os.environ.get("SUDO_UID", 0))
    require(uid and stat.S_ISREG(guard.st_mode) and guard.st_uid == uid
            and not guard.st_mode & 0o002, "Missing private guest marker")
    home = Path(pwd.getpwuid(uid).pw_dir)
    require(ROOT == home / ".research/osg" and ROOT.stat().st_uid == uid, "Wrong root")
    require(SCRIPT == ROOT / "cockpit/tests/hid-device-captures/linux-uhid/usb-loopback.py",
            "Wrong fixture location")
    return uid


def modules():
    return {row.split()[0] for row in Path("/proc/modules").read_text().splitlines()}


def load_modules(stack):
    names = ["udc_core", "libcomposite", "usb_f_hid", "usbip_core", "usbip_vudc", "vhci_hcd"]
    # Never unload a dependency that was already present when the test began.
    previous = modules()
    require(not set(names[1:]) & previous, "VM already uses a configured gadget or USB/IP")
    for name in names:
        if name not in previous:
            cmd("modprobe", name)
            stack.callback(unload, name)


def unload(name):
    for _ in range(80):
        if name not in modules():
            return
        if not subprocess.run(["rmmod", name], stderr=subprocess.DEVNULL).returncode:
            return
        time.sleep(0.05)
    cmd("rmmod", name)


def configure(stack):
    source = SCRIPT.with_name("joystick.c").read_text()
    report = source.split("const uint8_t descriptor[] = {", 1)[1].split("};", 1)[0]
    descriptor = bytes(int(x, 16) for x in re.findall(r"0x([0-9a-f]{2})", report))
    require(hashlib.sha256(descriptor).hexdigest() == DIGEST, "Pico joystick descriptor mismatch")
    require(not list(Path("/dev").glob("hidg*")), "Refusing pre-existing HID gadgets")
    load_modules(stack)
    require(not list(GADGET.parent.iterdir()), "Gadget controller is already in use")

    def directory(name):
        path = GADGET / name
        path.mkdir()
        stack.callback(path.rmdir)
        return path

    directory(".")
    for name, value in [("idVendor", "0x1209"), ("idProduct", "0x0909"), ("max_speed", "high-speed")]:
        (GADGET / name).write_text(value)
    strings = directory("strings/0x409")
    (strings / "manufacturer").write_text("OpenSimGear")
    (strings / "product").write_text("OSG H9 isolated joystick")
    (strings / "serialnumber").write_text("osg-h9-joystick-only")
    config = directory("configs/c.1")
    hid = directory("functions/hid.usb0")
    (hid / "subclass").write_text("0")
    (hid / "protocol").write_text("0")
    (hid / "report_length").write_text("7")
    (hid / "report_desc").write_bytes(descriptor)
    link = config / "hid.usb0"
    link.symlink_to(hid)
    stack.callback(link.unlink)
    (GADGET / "UDC").write_text(VUDC.name)
    stack.callback((GADGET / "UDC").write_text, "\n")
    require((VUDC / "usbip_status").read_text().strip() == "1", "Unexpected UDC status")
    until(DEVICE.exists, "Missing gadget node")
    return descriptor


def connect(stack):
    status = (VHCI / "status").read_text().splitlines()
    require(status[1].split()[:3] == ["hs", "0000", "004"], "Virtual USB port not free")
    # Kernel USB/IP uses a pair of connected streams. No daemon, listener or IP address.
    exporter, importer = socket.socketpair(socket.AF_UNIX, socket.SOCK_STREAM)
    stack.enter_context(exporter)
    stack.enter_context(importer)
    (VUDC / "usbip_sockfd").write_text(str(exporter.fileno()))
    stack.callback(detach_exporter)
    (VHCI / "attach").write_text(f"0 {importer.fileno()} 1 3")
    stack.callback(detach_importer)


def detach_exporter():
    if (VUDC / "usbip_status").read_text().strip() == "2":
        (VUDC / "usbip_sockfd").write_text("-1")


def detach_importer():
    if (VHCI / "status").read_text().splitlines()[1].split()[2] != "004":
        (VHCI / "detach").write_text("0")
        until(lambda: (VHCI / "status").read_text().splitlines()[1].split()[2] == "004",
              "USB/IP port did not detach")


def properties(node):
    return dict(line.split("=", 1) for line in subprocess.check_output(
        ["udevadm", "info", "--query=property", "--name", node], text=True
    ).splitlines() if "=" in line)


def access(uid, descriptor):
    def discovered():
        return list(VHCI.glob("usb*/*-*/*:*/0003:1209:0909.*/hidraw/hidraw*"))
    raw, = until(discovered, "No USB/IP joystick hidraw node")
    interface = raw.parent.parent
    require((interface / "report_descriptor").read_bytes() == descriptor, "Unexpected descriptor")
    require((interface.parent.parent / "serial").read_text().strip() == "osg-h9-joystick-only",
            "Wrong USB/IP serial")
    cmd("udevadm", "settle", "--timeout=6")
    events = list(interface.glob("input/input*/event*"))
    event, = events
    require((event.parent / "id/bustype").read_text().strip() == "0003", "Expected USB bus")
    nodes = [Path("/dev") / raw.name, Path("/dev/input") / event.name]
    props = properties(nodes[1])
    require(props.get("ID_INPUT_JOYSTICK") == "1" and "ID_INPUT_KEYBOARD" not in props
            and "ID_INPUT_MOUSE" not in props, "Expected only a joystick")
    for node, sysfs in zip(nodes, (raw, event)):
        device = node.lstat()
        require(stat.S_ISCHR(device.st_mode) and device.st_rdev == device_number(sysfs),
                "Unexpected device node")
        cmd("setfacl", "-m", f"u:{uid}:r", str(node))
    return [str(node) for node in nodes]


def device_number(sysfs):
    major, minor = (sysfs / "dev").read_text().split(":")
    return os.makedev(int(major), int(minor))


def stop(_signum, _frame):
    raise InterruptedError("Stopping USB/IP joystick")


def serve(uid):
    require(os.getuid() == 0 and socket.if_nameindex() == [(1, "lo")], "Isolated network required")
    require(os.readlink("/proc/self/ns/net") != os.readlink("/proc/1/ns/net"), "Guest network exposed")
    for sig in (signal.SIGHUP, signal.SIGTERM):
        signal.signal(sig, stop)
    with ExitStack() as stack:
        descriptor = configure(stack)
        connect(stack)
        nodes = access(uid, descriptor)
        # evdev can stop polling the interrupt endpoint as soon as the last
        # client exits. Keep the fixture's own verified joystick open until
        # the kernel has consumed the final release, even if Cockpit quit.
        monitor = os.open(nodes[1], os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
        stack.callback(os.close, monitor)
        require(os.fstat(monitor).st_rdev == device_number(
            Path("/sys/class/input") / Path(nodes[1]).name), "Joystick changed")
        fd = os.open(DEVICE, os.O_WRONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
        stack.callback(os.close, fd)
        require(os.fstat(fd).st_rdev == device_number(Path("/sys/class/hidg/hidg0")),
                "Unexpected gadget character device")
        print(json.dumps(nodes), flush=True)
        pressed = False
        # Only joystick report 1, bit 0 (BTN_TRIGGER), alternates. No external controls.
        while not select.select([sys.stdin], [], [], 0.13)[0]:
            pressed = not pressed
            try:
                os.write(fd, bytes([1, int(pressed)]))
            except BlockingIOError:
                pass
        require(select.select([], [fd], [], 1.0)[1], "Could not neutralize joystick")
        require(os.write(fd, bytes([1, 0])) == 2, "Incomplete neutral report")
        require(select.select([], [fd], [], 1.0)[1], "Neutral report was not consumed")
        keys = bytearray(96)
        # EVIOCGKEY for the same Linux input device, BTN_TRIGGER = 0x120.
        deadline = time.monotonic() + 1
        while True:
            fcntl.ioctl(monitor, 0x80004518 | (len(keys) << 16), keys)
            if not (keys[0x120 // 8] & 1):
                break
            require(time.monotonic() < deadline, "Joystick still reports a held button")
            time.sleep(.01)
    require(not any(Path(name).exists() for name in nodes), "Test devices did not retire")


def probe(event):
    packet = struct.Struct("llHHi")
    states = set()
    with open(event, "rb", buffering=0) as stream:
        deadline = time.monotonic() + 4
        while time.monotonic() < deadline and states != {0, 1}:
            if select.select([stream], [], [], .25)[0]:
                _, _, kind, code, value = packet.unpack(stream.read(packet.size))
                if kind == 1 and code == 0x120:
                    states.add(value)
    require(states == {0, 1}, "Expected both joystick button transitions")
    print("Guest USB/IP evdev joystick verified, pressed and released BTN_TRIGGER", flush=True)


def inspect():
    """Compare the ordinary Linux policy with the explicit read-only qualification path."""
    binary = ROOT / "controller-inspect"
    for args in ([], ["--qualification-probe"]):
        data = subprocess.check_output([binary, *args], text=True, timeout=15)
        rows = [json.loads(line) for line in data.splitlines()]
        inventories = [row for row in rows if "sources" in row]
        require(len(inventories) == 5, "Expected five capture inventories")
        if not args:
            require(all(row["backendStatus"] == "unavailable" and not row["sources"]
                        for row in inventories), "Unexpected ordinary Linux capture")
            continue
        for row in inventories:
            require(row["backendStatus"] == "qualification-probe", "Wrong capture mode")
            source, = row["sources"]
            require(source["online"] and source["baselineReady"] and source["backend"] == "linux-evdev"
                    and source["name"] == "OpenSimGear OSG H9 isolated joystick"
                    and source["controlCount"] == 19, "Unexpected qualification controller")
        controls = [row["controls"] for row in rows if "controls" in row]
        require(len(controls) == 5 and all(any(
            item["capability"]["id"] == "evdev:key:0120" and item["value"]["native"] in (0, 1)
            for item in snapshot) for snapshot in controls), "Missing live button state")
    print("Ordinary capture disabled. Qualification probe observed a live 19-control USB/IP joystick.")


def run(mode):
    require(os.getuid() != 0, "Start the test as the unprivileged guest user")
    helper = subprocess.Popen(
        ["sudo", "-n", "unshare", "--net", "--", "/usr/bin/python3", "-I", "-B", SCRIPT, "serve"],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    try:
        line = helper.stdout.readline()
        require(line, "USB/IP helper exited before enumeration")
        raw, event = json.loads(line)
        probe(event)
        if mode == "inspect":
            inspect()
        if mode == "profile":
            output = tempfile.mkdtemp(prefix="qualification-", dir=ROOT)
            print("Output", output, flush=True)
            os.environ["OSG_HID_TEST_NODE"] = raw
            cmd("xvfb-run", "-a", "dbus-run-session", "--", "bash", SCRIPT.with_name("desktop.sh"),
                ROOT, output, "profile")
    finally:
        helper.stdin.close()
        require(not helper.wait(timeout=45), "Virtual USB helper failed")
    print("USB/IP loopback retired", flush=True)


if __name__ == "__main__":
    owner = validate_guest()
    require(sys.argv[1:] in (["probe"], ["inspect"], ["profile"], ["serve"]), "Use probe, inspect or profile")
    if sys.argv[1] == "serve":
        serve(owner)
    else:
        run(sys.argv[1])
