# Live Linux HID acceptance in a disposable guest

This H9 fixture creates one virtual joystick through Linux UHID. It uses
the [Pico W debug descriptor](../../../docs/hid/qualification/macos-pico.md)
with a synthetic bus identity. A repeating cycle sends neutral and active
shifter and pedal values, plus neutral packets for the other three report
IDs. The producer accepts only input GETs for those five IDs. An output or
SET request fails the run.

The kernel creates a real hidraw node in the guest. The standard Cockpit
development binary, WebKitGTK and authenticated HTTP MCP clients share that
node. The fixture uses no application backend replacement, game, physical
USB controller or host input device.

## Guest setup

Use a fresh dedicated Lima VM named `osghid` with hostname `lima-osghid`,
plain networking, no host filesystem mounts and no USB passthrough. A
container sharing a kernel with the host or other workloads is unsuitable.
The tested guest runs Ubuntu 24.04 arm64. Its kernel must supply `/dev/uhid`
and hidraw. The UHID runner uses those existing devices. The optional
USB/IP fixture below also needs virtual USB modules inside this guest.

Provision the guest with `acl`, `udev`, Python 3, a C compiler and Linux
headers, `curl`, Xvfb, xauth, D-Bus, GNOME Keyring and the Cockpit Linux
runtime dependencies. Use a disposable guest account with noninteractive
`sudo` for `setfacl` if device permissions require it. The launcher checks
the guest identity and marker, snapshots pre-existing hidraw names, and
verifies a single new node's test identity and descriptor hash before
granting read access. It restores the initial UHID ACL and checks that the
new node disappears on exit.

In the dedicated guest, use a private copy of this checkout under
`$HOME/.research/osg/cockpit`. Install the pinned Node and pnpm dependencies
and build the desktop application, or transfer an equivalent Linux build
and its matching frontend and dependencies from a build VM. Include the
entire `node_modules` tree with its symlinks, plus `src-tauri/build.rs` for
the Vite watcher. Keep developer configuration and credentials outside the
guest. When building inside the guest, use the normal Linux build prerequisites.

```sh
cd "$HOME/.research/osg/cockpit"
pnpm install --frozen-lockfile
CARGO_TARGET_DIR="$PWD/../target" cargo build --locked \
  --manifest-path src-tauri/Cargo.toml --bin osg-cockpit
cp ../target/debug/osg-cockpit ../osg-cockpit
```

## Run in the guest

Reserve loopback ports 1420, 9928 and 54438. Mark only this disposable
guest. The first command sequence tests the Linux kernel path independently.
The second runs the application with a temporary home, database, keyring
and display. Each invocation creates a separate `qualification-*` directory.

```sh
cd "$HOME/.research/osg"
test "$(hostname)" = lima-osghid && touch .dedicated-test-guest
bash cockpit/tests/hid-device-captures/linux-uhid/run.sh probe
bash cockpit/tests/hid-device-captures/linux-uhid/run.sh
```

The launcher runs [the shared native acceptance](../../ui/controller-hid-native.mjs)
with the Linux WebKit adapter. It checks matching UI and MCP packets at
the same sequence, live recording, input GETs, chunked MCP export, WebView
export at the browser download boundary, import, replay, stale generation
rejection and credential revocation. A final guest-only disconnect tests
recording retirement. Keep the private run directories out of source control.

The result applies to a virtual Linux joystick and a development application.
Physical USB transport, hardware-specific GET behavior, real sleep or
permission loss, packaged applications and other platforms require
independent qualification.

## 12 December 2026 results

The Ubuntu 24.04 arm64 guest ran kernel `6.8.0-117-generic`. The independent
probe matched seven expected wire frames and all five input GETs. The
development binary had SHA-256
`cee2974137595b04acc2d363d47b6b44f8d0ac52b4bad144ec5e0af816ea267e`.
All three runs passed with the following observed counts. The two recording
columns identify which client started the capture and exclude terminal markers.

| Run | Matching live UI and MCP packets | MCP recording | UI recording | Input GETs | Unexpected writes |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 29 | 31 | 21 | 2 | 0 |
| 2 | 26 | 32 | 20 | 2 | 0 |
| 3 | 18 | 22 | 22 | 2 | 0 |

Every archive contained all seven wire frames. WebView downloads matched
chunked MCP exports and replay preserved the recorded observations. Removing
the joystick during a third recording yielded `removed` in each run, retired
the capture generation and removed the fixture from inventory.

Two deterministic Rust regressions cover a packet already decoding when
recording begins and a terminal marker racing the last packet. Both originally
failed replay import with `Recording timestamps must be ordered`. The recorder
now uses the acquisition clock for Stop and credential revocation, retains the
first packet's original timestamp and bounds terminal markers at the last
observation. Run the focused regression checks in a build VM with
`cargo test --locked --manifest-path crates/controller-input/Cargo.toml --lib recording_clock`.

The instrumented controller library passed 323 regular tests and six
namespace tests. The guest required scoped sudo for the namespace tests
because the default Ubuntu user policy blocked bubblewrap loopback setup.
The other tests ran as the guest account. The guest's merged LLVM profiles
passed the repository production line checks across 73 modules, with
71.31% minimum, 96.01% for `hid/recording.rs` and 98.24% for `hid/session.rs`.
The separate [session load test](../../../docs/hid/qualification/native-load.md)
uses synthetic input and the optimized build.

## Optional USB/IP joystick for the Linux evdev probe

The Linux controller inventory excludes the UHID virtual bus. A separate
[USB/IP loopback fixture](usb-loopback.py) sends the same fixed Pico
descriptor through a virtual USB gadget and host controller in the marked
guest. This covers the Linux evdev qualification path. Normal Linux desktop
startup keeps that path disabled. No physical USB device is attached.

Use the same disposable guest and unprivileged user as above. The guest
must have configfs mounted at `/sys/kernel/config`, with no other configured
gadgets or USB/IP users. It needs `kmod`, `util-linux`, `acl`, `udev`, Python 3,
and matching kernel modules for `usbip_vudc`, `vhci_hcd`, `usb_f_hid`,
`libcomposite`, `usbip_core` and `udc_core`. Ubuntu 24.04 provided these
in the test guest. The fixture invokes a privileged guest helper using
noninteractive sudo. Run only a trusted checkout in this dedicated VM.

The helper operates in a new network namespace and joins the two USB/IP
kernel endpoints with a private Unix socket pair. It starts no daemon and
opens no listening port. It verifies the virtual USB path, descriptor,
serial, device numbers and udev joystick classification before granting the
guest account read access. Only the first joystick button alternates. The
helper retires the device and unloads the modules it added on exit.

From the guest, run the direct kernel test, then compare the ordinary
controller service with its explicit qualification mode. The inspector
can also be built on a matching Linux build VM and transferred to
`$HOME/.research/osg/controller-inspect`.

```sh
cd "$HOME/.research/osg"
fixture=cockpit/tests/hid-device-captures/linux-uhid/usb-loopback.py
python3 -IB "$fixture" probe
CARGO_TARGET_DIR="$PWD/target" cargo build --locked \
  --manifest-path cockpit/crates/controller-input/Cargo.toml --example inspect
cp target/debug/examples/inspect controller-inspect
python3 -IB "$fixture" inspect
```

On 12 December 2026 both runs observed `BTN_TRIGGER` pressed and released
through evdev. All five ordinary inventories reported unavailable capture.
All five qualification inventories reported one live `linux-evdev` source,
19 controls, a ready baseline and a current button value. The fixture
removed its device nodes and gadget and restored the original module set.
The optional `profile` mode requires a dedicated desktop qualification build
with the read-only controller probe enabled.

## Mounted profile test

Ordinary Linux startup keeps normalized evdev capture disabled. The
[probe preparation script](profile-probe.py) changes one constructor in a
separate exported source copy. It requires a Linux debug binary, the private
profile flag and the exact guest hostname. Keep that binary separate from
both the ordinary application and all release artifacts.

From the maintained checkout in a Linux build VM with the desktop dependencies,
use a fresh export and a separate Cargo target. Include the same compiled
frontend assets as the original checkout if the build embeds them.

```sh
mkdir -p .research
probe=$(mktemp -d "$PWD/.research/joystick-app.XXXXXXXX")
mkdir "$probe/cockpit"
git ls-files -co --exclude-standard -z | tar --null -T - -cf - | tar -xf - -C "$probe/cockpit"
python3 -IB tests/hid-device-captures/linux-uhid/profile-probe.py "$probe/cockpit"
CARGO_TARGET_DIR="$probe/target" cargo build --locked \
  --manifest-path "$probe/cockpit/src-tauri/Cargo.toml" --bin osg-cockpit
```

In the dedicated guest, stage that executable as
`$HOME/.research/osg/qualification-only` and retain the original
`osg-cockpit` for the raw HID case. Run the following in the guest.

```sh
cd "$HOME/.research/osg"
python3 -IB cockpit/tests/hid-device-captures/linux-uhid/usb-loopback.py profile
```

### Results on 12 December

The instrumented guest application had SHA-256
`bb8b70ba4867262db38f47da14aacd9e9103d3558013e7c039eb2dc77d7a0729`.
The guest-only launcher had SHA-256
`8c374570fc018229938d30f94d6fb688f2844047d942969dfc9012b3a679e832`.
Three consecutive complete runs passed. Each used a fresh database and
disposable MCP credentials. The mounted editor rejected an incomplete
port map, allowed editing a full map with a missing source and refused to
save it. The SDK observed the sole live 19-control USB joystick and
replaced the broken pin with an observed button and contract hash. The
stored profile retained the local assignment. The portable export preserved
the graph and omitted both local source IDs. A separate application step
used a profile without the workstation bindings.

An earlier run passed the editor assertions but failed to send the final
neutral report after the last evdev client exited. The fixture now holds
its own reader open until the report is consumed and the kernel reports
the released button. Three kernel-only checks, the inspector comparison
and all three final profile runs retired their devices. The guest had no
fixture gadget, virtual USB host module or controller module left afterward.
This result covers the explicit Linux qualification path only.
