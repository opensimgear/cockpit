# macOS physical HID reception with a Linux VM

On 12 December 2026, a Linux arm64 VM drove an attached OpenSimGear Pico W
Debug Gateway through the native macOS arm64 controller service. The existing
protocol 3 firmware (0.1.0, USB CAFE:4010) supplied five joystick report IDs.
No firmware update or persistent layout change was needed.

## What failed and what changed

At idle, the development reader processed only nine callbacks before reporting
queue overflow at 588 ms. The optimized reader stopped at 23 callbacks after
572 ms. Synchronous process permission checks ran twice per callback. The
receiver now shares a check only among callbacks queued before that check
began. A subsequent arrival forces another check. Even idle or backlogged
readers recheck at 100 ms intervals. GET checks access before and after the
operation and charges that time to its deadline. Registry identity, descriptor,
removal and queue health still gate individual deliveries.

## Automated retest

| Controller service | First capture | Explicit input GET | Reopened idle capture |
| --- | --- | --- | --- |
| Development | 258 raw reports, 4 elements | 2 passed | 997 reports in 2.008 s |
| Optimized | 266 raw reports, 4 elements | 2 passed | 1,005 reports in 2.029 s |

Both runs compared all 41 IOHID elements, the registry ID and descriptor with
the independent Swift probe. The descriptor SHA-256 was
`2caebdc4c33e94eaba07aedb7b95e79115f9d78d75dca166dae391bd70036c1a`.
The driver verified shifter button 1 at 0 → 1 → 0 and pedal X at
0 → 65,535 → 0. Each transition arrived in both raw decoded reports and
the matching IOHID element cookie. Callback sequences were contiguous.
Every open was closed. A new generation rejected the old cursor and observed
neutral controls. These are separate callback observations, without a claim
that two APIs expose the same bus packet.

## Repeat the test

Run on an idle Mac with one protocol 3 board publishing the default shifter
and pedals. Stop any controller mapping and game sessions before testing.
The host bridge checks for non-neutral controls, busy serial ports and HID
queue activity. Only the two temporary debug inputs are exercised. The driver
and bridge both release held controls on failure. An exclusive CDC session
also benefits from the firmware's disconnect watchdog.

In this example, a running Linux VM container named `osg-1212` has Node 24,
the workspace mounted read-only at `/src` and an isolated writable results
directory at `/results`. From the Cockpit checkout, use a fresh output directory.

```sh
h="$PWD/../.research/hid-qualification"
mkdir -p "$h"
swiftc tests/hid-device-captures/probe-macos-elements.swift \
  -module-cache-path "$h/swift-cache" -framework IOKit -o "$h/probe-macos-elements"
export CARGO_TARGET_DIR="$h/target"
cargo build --locked --manifest-path crates/controller-input/Cargo.toml --example macos_pico
python3 tests/hid-device-captures/capture-macos-pico.py \
  --probe "$h/probe-macos-elements" --reader "$h/target/debug/examples/macos_pico" \
  --exercise-inputs -- docker --context colima exec -i osg-1212 \
  node /src/cockpit/tests/hid-device-captures/qualify-macos-pico.mjs /results/hid-development
```

For the optimized run, build with `--release`, use
`$h/target/release/examples/macos_pico` and select a fresh VM result path.
Both are development qualification tools. The receipt includes exact
descriptor bytes and callback history. Keep it private.

## Portable tests and boundaries

In the Linux VM, the instrumented controller library passed 321 tests outside
the namespace group, and the same binary passed all six namespace tests under
Ubuntu's packaged bubblewrap. The latter used VM sudo because Ubuntu's
unprivileged user namespace policy blocked the helper. No policy was changed.
The merged LLVM profiles cleared the 71% gate in all 73 modules, with
97.08% for the portable macOS receiver and a minimum of 71.31%. The Linux
and macOS receipt validators passed ten Node tests.

The [optimized load test](native-load.md) also passed. All four fast readers
received and checked 60,000 packets each. In the separate stalled-reader
run each received 60,000 packets and checked the retained 4,096-packet tail.
These generated packets measure session behavior separately from USB.

The native service test does not qualify a packaged app, live WebView/MCP
parity, cable removal, permission revocation by the OS, sleep, or another
device class. [#182](https://github.com/opensimgear/cockpit/issues/182) and
[#187](https://github.com/opensimgear/cockpit/issues/187) retain those gates.
