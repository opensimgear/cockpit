# Reactive integrated acceptance audit, 28 November 2026

This acceptance audit inspected committed Cockpit source
`91724020b8070f1d4c47c1ee9a75e02ab01e0e47` and the current bodies of
[#198](https://github.com/opensimgear/cockpit/issues/198) and
[#199](https://github.com/opensimgear/cockpit/issues/199). It adds no
production implementation or new physical hardware qualification.

## Current integrated boundaries

The two substantive original R9 criteria still open are the complete
parent matrix and its separately attributed timing measurements. The
feature-remains-open checkbox is a completion condition, not a separate
delivered capability. The authored 30-minute software soak, software fault
scenarios, local suite requirements and refresh/acquisition inventory have
recorded acceptance in #198. These do not qualify the operator's combined
physical and actual-simulator workload.

| Boundary | Recorded result | Remaining acceptance |
| --- | --- | --- |
| Physical Windows controller preview, destination and reconnect | [Rig measurements and completed held-unplug/reconnect](2026-11-13-controller-latency.md) | Other hardware, HidHide, physical desktop output and the integrated soak remain open. |
| Actual DCS ownship | [TF-51D profile, inspector and browser-panel delivery; pause and recovery](2026-11-13-dcs-live-baseline.md) | Context/export-permission transitions, a clean simulator restart with the restored exporter and the full refresh/socket/timing matrix remain open. |
| Actual DCS command and feedback | [Simultaneous physical vJoy and DCS routing](2026-11-13-dcs-live-baseline.md#completed-simultaneous-physical-vjoy-and-dcs-routing) | The panel drove DCS; panel input to vJoy alongside actual DCS was not exercised. The combined soak remains open. |
| Windows process monitoring | Existing event-denial/fallback and authored integration evidence | Operator consent, granted event delivery, exact helper lifetime and access withdrawal/recovery on real X-Plane/Assetto remain open. |
| Other simulators | Authored adapter tests and running-Cockpit fixtures | Actual Assetto Corsa/Competizione/EVO/Rally and X-Plane 11/12 transitions and timing remain open. |
| Modules and companion boards | Host/firmware software evidence | Exact flashed-image physical USB/CAN/ESP32 reconnect, configuration, held input and touch scenarios remain open. Sunton is separately deferred by the recorded scope decision. |
| Other native platforms and mobile | Existing platform/software evidence | Physical Linux/macOS controller qualification and Android/iOS device qualification after #55/#56 remain open. |

The earlier [November 9 evidence index](2026-11-09-reactive-evidence-index.md)
and [remaining-acceptance ledger](../reactive/remaining-acceptance.md) predate
the completed November 13–14 controller and DCS checkpoints. Their broad
physical/actual-simulator statements must be read with the newer records;
neither the individual checkpoints nor this audit closes #198 or #199.

## Fresh software checks

The following existing diagnostic/model checks passed on the audited source:

```text
node --test scripts/reactive/physical-vjoy-timing.test.mjs src/lib/game-telemetry.test.mjs
16 tests; 16 passed; 0 failed; 0 skipped
```

Five timing-verifier tests exercise ordered edge joins, neutral preflight,
clock bounds, budget misses, overflow/device replacement and invalid receipt
or capture windows. Eleven telemetry-model tests cover canonical capture
identity, malformed pages, stale/error distinction, selection, hidden-reader
retirement and late-reply fencing. They establish software checks only;
they do not measure a fresh physical or simulator session.

## Authenticated browser input to virtual destination

A private Windows dev Cockpit ran the existing
`tests/ui/dcs-physics-native.mjs` fixture with its combined panel/vJoy mode.
The fixture paired an actual authenticated browser companion over local
TLS, published the compiled timing panel and routed its press input to
vJoy slot 1 button 2. A separate authored debug source used button 1.
Loopback BIOS/ownship publishers and a private fixture process provided
authored DCS telemetry; actual DCS was not launched or controlled.

The first run failed the final debug edge assertion. Its five-second
Raw Input receiver had ended before the closed-preview transitions and
Stop. This was a fixture capture-window defect. The helper now requests
a bounded 15-second receiver for the default case too, and every run
requires the receiver end timestamp to follow Stop. The failed evidence
is retained at `.research/dcs-physics-native/1795899119859/evidence.json`.

After that correction the complete fixture passed: one test, no skips,
no cleanup errors, in 59.05 seconds. Independent Windows Raw Input matched
all 65 debug transitions, the two closed-preview transitions and the
final debug release. The panel destination received exactly press and
release; both held buttons released 1.374 ms after Stop submission. The
receiver continued for another 8,453.863 ms after Stop. Slot 1 was free.
The same panel session/publication received fresh true, stale, fresh true
and fresh false feedback while its input route remained active.
Closing previews caused zero new preview subscriptions or reads.
The fixture's authored telemetry/presentation timing checks had no misses.
These measurements are software fixture results, not physical capture
latency or actual simulator confirmation.

Profile `193488ee-9d6c-4b75-b4c8-8f1ee2861a6d`, revision 2, was removed
after the test. An independent final read confirmed a stopped profile
with no owner, free vJoy slots 1–3, a disabled companion listener, zero
active connections and no peers. The private database and WebView live
under `.tmp/reactive-integration-20261128`.
The private Cockpit was then closed with a standard window close request.
Host-context inspection found zero remaining owned parent/child, fixture or
private WebView processes and no listener on diagnostic port 9228. The
preexisting Vite server still returned HTTP 200. The fixture restored its
private game registry/provider settings; no host driver policy or Windows
registry settings were changed by this run.

| Artifact | SHA-256 |
| --- | --- |
| Dev executable used by the run | `eb402b6360653e1e5d586becb5c1f8d7611b75939e92c5dc9a08921f8d738a45` |
| Receiver rebuilt from checked-in `RawInputProbe.cs` | `07f500af8056f273fb2f16a40b23c51678439b019150e1735f772eadeb86e993` |
| `.research/dcs-physics-native/1795899223074/evidence.json` | `94d870245230a161fdc415fb3f9220e3e15db2dc5d873ea7809de50b1f9c6286` |

The existing dev executable's exact source-build provenance was not
established. Its content hash identifies this run; it is not asserted to
be a clean build of the audited commit. The receiver assertions consume
the independent raw records during execution; the evidence JSON retains
the resulting counts and margins, not the full raw receiver stream.
Actual DCS plus panel-to-vJoy acceptance and the combined soak remain open.

## Reproduction limits

Initial local HTTP probes could not reach ports 1420, 5173 or 9222 in
the command sandbox. An authorized host-context probe found the existing
Vite server on 1420. The scoped fixture used a new isolated native Cockpit
on CDP 9228. Repeating the already-qualified idle baseline was unnecessary.

The local raw-trace roots referenced by the latest actual DCS/control and
held-unplug records were absent from this checkout:
`.research/c193-reconnect/reader-budget-max` and
`.research/reactive/preview-delivery-handoff/clock-calibration`.
Their published trace hashes were not independently rechecked during this
audit. The dated records remain historical evidence on their named builds,
not new acceptance on the audited revision.

## Windows HID worker and portable shell checks

Windows HID sessions opened on collections without Input reports now park on
the GET/Stop command channel. Revoke wakes a parked worker. An input-capable
collection still uses native timed I/O. Tests control the reader to exercise
expiry, queued and in-flight commands, busy rejection, retirement and Drop.
The clean Windows suite passed 349 tests with one separately invoked load test
ignored. All 80 production modules passed the 71% coverage gate, including
81.14% for the native backend and 97.12% for session handling. The rebuilt
Windows Cockpit also passed the physical T-Rudder Debug/MCP capture-generation
fixture. That physical collection exercises the streaming path; the controlled
reader exercises the GET-only path.

The [private authenticated mobile builds](https://github.com/opensimgear/cockpit/actions/runs/46188920670)
compiled the Android arm64 debug APK and arm64 iOS simulator application with
`mobile-qualification` enabled at `05225a46`. No artifact was distributed.
All 12 POSIX packaging and project-generation tests passed in Ubuntu WSL.
Signed-device installation, protected storage, permissions, lifecycle and
reconnect acceptance remain with [Android #55](https://github.com/opensimgear/cockpit/issues/55)
and [iOS #56](https://github.com/opensimgear/cockpit/issues/56).

## macOS LaunchAgent delivery

The [hosted macOS settings test](https://github.com/opensimgear/cockpit/actions/runs/46189723822/job/141117536430)
passed on macOS 15.8.2 arm64 (Darwin 24.6.0), revision `b2d34cd2`. It opened
General Settings in the native dev WebView and subscribed to
`settings.autostart` over authenticated HTTP MCP with a read-only credential.
Creating an inert registration, atomically replacing it, removing it, creating
it while General was hidden, and removing it again produced the MCP sequence
`false → true → false → true → false`. Replacing a present plist preserves the
enabled value. The visible switch matched each change and reopening General
displayed the latest baseline. The component issued exactly two
`desktop_preferences` requests, one per opening. The private registration was
absent before and after the run, and the test revoked the credential and
restored listener settings. This qualifies registration observation; no login
or launch-on-login behavior was exercised.
