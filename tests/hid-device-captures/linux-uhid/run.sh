#!/usr/bin/env bash
set -euo pipefail
umask 077
[[ $(hostname) == lima-osghid && $PWD == "$HOME/.research/osg" && -f .dedicated-test-guest && $UID != 0 ]]
systemd-detect-virt --vm --quiet
[[ $# == 0 || ( $# == 1 && $1 == probe ) ]]
[[ -c /dev/uhid && ! -L /dev/uhid ]]
shopt -s nullglob
declare -A before=()
for entry in /sys/class/hidraw/hidraw*; do before["$entry"]=1; done
added(){
  nodes=()
  for entry in /sys/class/hidraw/hidraw*; do
    if [[ -z ${before[$entry]+present} ]]; then nodes+=("$entry"); fi
  done
  [[ ${#nodes[@]} -gt 0 ]]
}
root=$PWD
out=$(mktemp -d "$root/qualification-XXXXXXXX")
echo "Output $out"
src="$root/cockpit/tests/hid-device-captures/linux-uhid"
cc -std=c17 -Wall -Wextra -Werror -O2 "$src/joystick.c" -o "$out/joystick"
fixture=
node=
acl=
cleanup(){
  local status=$?
  if [[ -n $fixture ]]; then
    if [[ ! -e $out/disconnect.flag ]]; then kill -TERM "$fixture" 2>/dev/null || true; fi
    wait "$fixture" || status=1
    cat "$out/joystick.log"
    if [[ -n $node ]]; then
      for _ in {1..50}; do
        if [[ ! -e $node ]]; then break; fi
        sleep .1
      done
      if [[ -e $node ]]; then echo "Fixture node did not retire"; status=1; fi
    fi
  fi
  if [[ -n $acl ]]; then
    sudo -n setfacl --set-file="$out/uhid-original.acl" /dev/uhid || status=1
    getfacl -cpn /dev/uhid | cmp - "$out/uhid-original.acl" || status=1
  fi
  exit "$status"
}
trap cleanup EXIT
if [[ ! -r /dev/uhid || ! -w /dev/uhid ]]; then
  getfacl -cpn /dev/uhid > "$out/uhid-original.acl"
  sudo -n setfacl -m "u:$UID:rw" /dev/uhid
  acl=1
fi
OSG_HID_DISCONNECT="$out/disconnect.flag" "$out/joystick" > "$out/joystick.log" 2>&1 &
fixture=$!
for _ in {1..100}; do
  kill -0 "$fixture"
  if added; then break; fi
  sleep .1
done
udevadm settle --timeout=6
added
[[ ${#nodes[@]} == 1 && -d ${nodes[0]} ]]
sys=${nodes[0]}
grep -qx 'HID_ID=0006:00001209:00000909' "$sys/device/uevent"
grep -qx 'HID_NAME=OSG H9 isolated joystick' "$sys/device/uevent"
grep -qx 'HID_UNIQ=osg-h9-joystick-only' "$sys/device/uevent"
echo "2caebdc4c33e94eaba07aedb7b95e79115f9d78d75dca166dae391bd70036c1a  $sys/device/report_descriptor" | sha256sum -c -
node=/dev/${sys##*/}
[[ -c $node && ! -L $node ]]
if [[ ! -r $node ]]; then sudo -n setfacl -m "u:$UID:r" "$node"; fi
export OSG_HID_TEST_NODE=$node
if [[ ${1:-} == probe ]]; then
  python3 - "$node" <<'PY'
import fcntl, os, platform, select, sys, time
fd = os.open(sys.argv[1], os.O_RDONLY | os.O_NONBLOCK | os.O_NOFOLLOW)
observed=set()
deadline = time.monotonic() + 3
while time.monotonic() < deadline and len(observed) < 7:
    if select.select([fd], [], [], 0.3)[0]:
        observed.add(os.read(fd, 64).hex())
assert observed == {'0100','0101','02000000000000','02ffff00000000','030000','040000','0500'}, observed
print("Matched all seven expected wire frames via the Linux hidraw node")
assert platform.machine() in ('aarch64', 'x86_64')
for report, length in enumerate([2, 7, 3, 3, 2], 1):
    buffer = bytearray(length)
    buffer[0] = report
    # HIDIOCGINPUT(length) from linux/hidraw.h on the tested Linux ABI.
    received = fcntl.ioctl(fd, 0xC000480A | (length << 16), buffer)
    assert received == length and buffer[0] == report and buffer.hex() in observed
print("Matched input GET responses for all five report IDs")
os.close(fd)
PY
else
  xvfb-run -a dbus-run-session -- bash "$src/desktop.sh" "$root" "$out"
fi
