# Platform and lifecycle qualification

This ledger supports [H9 #187](https://github.com/opensimgear/cockpit/issues/187).
Record software tests, running native development, packaged runtime, and physical
hardware separately. A successful build, an empty inventory, a hosted virtual
keyboard, or an authored fixture does not qualify physical reception.

## Platform evidence

| Platform | Native software and development runtime | Package | Physical hardware |
| --- | --- | --- | --- |
| Windows x64 | The [Windows procedure](../windows-receiver.md) compares selected native collection capabilities and input bytes with independent Raw Input evidence. H9 Windows controller coverage passed all 80 modules at the 71% floor. Running development UI/MCP results are recorded separately from this ledger. | At committed `acd82162`, NSIS and portable ZIP builds passed. The extracted portable app's `tauri.localhost` page served real gateway requests across two launches using isolated SQLite/config: 24 interfaces each time; selected T-Rudder received 64-byte report sequence 1; termination with its generation open; restart rejected that prior generation; fresh open received 64 bytes at sequence 1 and acknowledged close. NSIS was built, not installed. | The H9 portable run establishes selected T-Rudder idle reception and restart fencing. [Archived Windows corpus](../../../tests/hid-device-captures/README.md) additionally covers Gladiator EVO R idle reports. Physical transitions, hardware feature GET, sleep/resume and other hardware classes remain unqualified. |
| Linux x86_64, Ubuntu on WSL2 | At committed `acd82162`, `cargo test --locked --manifest-path crates/controller-input/Cargo.toml` passed 308 tests, zero failures. `scripts/controller-coverage.py` passed all 71 modules; lowest production coverage was `linux_hid/receiver.rs`, 71.31%. [H3 development evidence](../linux-receiver.md) records real T-Rudder hidraw reception and comparison with the portable decoder. | At the same revision, `pnpm tauri build --debug --bundles deb -- --locked` passed. The extracted Debian executable launched under WSLg, served a real `controller_hid_list` request through its packaged WebKitGTK page, stopped, restarted with the same isolated SQLite/config and served the request again. Both inventories were complete with zero interfaces, no failures and no truncation. Both owned processes stopped. This checks package startup/restart and gateway access; no selected capture was possible. | [Archived T-Rudder capture](../../../tests/hid-device-captures/linux-vkb-t-rudder-idle.json): identical 287-byte descriptor; 18 Cockpit reports and 15 independent reports in overlapping windows; idle only. No hidraw device was exposed for H9's package smoke; hardware package reception was not run. |
| macOS 15 hosted runner | At `886314d6`, [native job](https://github.com/opensimgear/cockpit/actions/runs/46170126591/job/141056419984) passed controller coverage, receiver validator tests and independent IORegistry metadata comparison. Hosted virtual interfaces establish discovery/metadata evidence. | At the same revision, [package job](https://github.com/opensimgear/cockpit/actions/runs/46170126591/job/141056419382) built an ad-hoc-signed debug `.app`, verified its signature and kept its executable alive for five seconds. This is build/signature/launch evidence, not a receive/record/replay package acceptance run or notarized distribution qualification. | Not run. The [macOS procedure](../macos-receiver.md) requires separate development and package receipts, exact element identity, callback provenance, and independent metadata. Physical Mac follow-up remains [#182](https://github.com/opensimgear/cockpit/issues/182). |

The H9 [hosted macOS native job](https://github.com/opensimgear/cockpit/actions/runs/46177103185/job/141078176194)
passed controller coverage, metadata comparison and the four-interface [native load test](native-load.md)
at `8aa0734f`. The [H9 packaged-app job](https://github.com/opensimgear/cockpit/actions/runs/46176163193/job/141075239044)
also verified and launched the debug bundle at `b37b79ec`. Both runs used hosted hardware.

The latest inspected [daily native run](https://github.com/opensimgear/cockpit/actions/runs/46135614755)
at `cdecf10a` failed. Its [Ubuntu controller job](https://github.com/opensimgear/cockpit/actions/runs/46135614755/job/140950273686),
[Windows controller job](https://github.com/opensimgear/cockpit/actions/runs/46135614755/job/140950273707)
and [Windows package job](https://github.com/opensimgear/cockpit/actions/runs/46135614755/job/140950273746)
must not be reported as passes. `ci-native.yml` is a reusable workflow; its Ubuntu
controller checks do not themselves compile and launch the Linux desktop package.

The [last standalone successful Windows package run](https://github.com/opensimgear/cockpit/actions/runs/40091879973)
used `c5c0151e`, before H1–H8. It cannot qualify the integrated HID feature; use the
separate local package receipts above. Local H9 artifacts identify committed
`acd821622b77aeeb23a060b91d5c365c068e5c7f`:

| Artifact | SHA-256 | Scope |
| --- | --- | --- |
| Windows NSIS installer, 28,455,339 bytes | `2bf3bbc13f05b00e99945073b01633e54afe920f076027bc6d46aa3331027362` | Built; installation not run |
| Windows portable ZIP, 34,186,222 bytes | `0027270fc4db22a7cd85872f1c0edcd42f7d91a2f3b2745c3ed3e894b0b335b7` | Extracted executable received idle input across restart |
| Linux debug Debian package | `a843750455a324331b4f277aaa3d6b2f664e68e7ff8efca998a1b441623ae420` | Extracted executable launched and queried twice |
| Linux extracted executable | `038136d2c6702fc16659574f0612535bb59ddfcb941288f8202cb9cb5cb2f2b6` | Exact packaged binary for both launches |

Linux local receipts are under ignored `.research/h187-platform/`: `build.log`,
`linux-controller-tests.log`, `linux-controller-coverage.log`,
`linux-coverage-summary.json`, `package-smoke.json`, and separate
`initial/linux-hidraw-inventory.json` / `restarted/linux-hidraw-inventory.json`.
The inventory runner itself records source revision as unestablished; the enclosing
package receipt ties its run to the isolated `git archive HEAD` source and artifact
hashes. Local debug-package results do not establish signed release distribution,
all Linux distributions, or physical-device behavior.

## Lifecycle boundaries and remaining acceptance

| Behavior | Evidence required for acceptance | Current boundary |
| --- | --- | --- |
| Start/stop and reopen | Same selected native target; acknowledged close; fresh generation; no report after retirement | Deterministic receiver/service tests and running H9 acceptance can establish software behavior. A metadata-only package launch does not. |
| App restart | Record exact artifact, closed sessions, retained last-observed metadata, no revived live sample or activation | Windows portable proved old-generation rejection then fresh reception. Linux extracted package proved relaunch and truthful inventory only; it had no device/sample to retire. |
| Unplug/reconnect and descriptor replacement | Retired generation and descriptor retained as history; replacement receives fresh authority; late callbacks fenced | Fixture tests do not establish a physical unplug. Physical acceptance remains incomplete. |
| Sleep/resume and access revocation | Native host/device observations, exact terminal/access state and generation after resume | Not induced by H9 automation. Tests of timeout, denial and generation handling remain software evidence. |
| Background capture | Continued callback sequence or explicit gap/terminal result while unfocused/minimized | Requires an actual native run; a process-alive package check does not qualify capture. |
| Keyboard/mouse, consumer, sensor, vendor, composite and multi-report hardware | Exact selected collection, truthful access state, descriptor/capability provenance, original input evidence where available | Authored construct corpus and metadata checks are separate from the two Windows controller products and one Linux controller product. No representative physical sweep is claimed. |
| Sustained capture | Sequence/order, upstream-loss limitations, bounded queue/recording growth and responsive UI under other services | Native synthetic load and unit tests must retain their fixture provenance. Neither establishes unobservable upstream loss or a physical device's full report rate. |

Physical Windows/Linux device acceptance also has an existing tracker,
[#8](https://github.com/opensimgear/cockpit/issues/8). Its serial/STM32 scope is broader
than HID H9; it does not silently close H9's missing hardware checks. Until an
explicitly agreed follow-up covers each remaining item, keep that H9 outcome open.
No package smoke authorizes a feature GET, SET_REPORT, virtual-slot provisioning,
physical output or force-feedback forwarding.
