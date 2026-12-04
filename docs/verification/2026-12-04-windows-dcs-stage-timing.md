# Windows authored DCS stage timing, 4 December 2026

The scoped Windows fixture passed **1/1 tests, no skips**, in 67.402 seconds
(67.560 seconds including the test runner). It ran from 02:19:58.992 to
02:21:06.364 UTC. This adds separately attributed software timing evidence to
[#198](https://github.com/opensimgear/cockpit/issues/198), following the
[November 28 integrated audit](2026-11-28-reactive-integration.md).

## Method and source boundaries

The private native Cockpit used production source equivalent to
`c7cf73b1efec8897d3567f0ed8c0c03b416e3cf6`, built with
`reactive-qualification`. The fixture scripts were the current working tree.
The executable and evidence hashes below identify the exact artifacts. A
private fixture process and loopback BIOS/ownship publishers supplied authored
DCS data. Actual DCS was closed. Two separately authenticated browser panels
received the same 24 unique ownship markers, with alternating lamp states.

Each marker joins the native capture and reducer records by its unique value,
retaining source, generation and sequence identity. Both panels timestamp feedback receipt and
the production canvas `putImageData` write separately. Before/after Node to
browser clock brackets intersected. Panel alignment uncertainties were
±0.277850 and ±0.313900 ms. These are canvas-write measurements, without
display scan-out or photon timing. The later telemetry inspection series used
48 unique values while one reader deliberately withheld its receipt.

For virtual output, the qualification trace timestamps successful `UpdateVJD`
calls at entry and return on the Windows QPC clock. An independent Raw Input
receiver supplies ordered button masks on the same clock. Counts, masks and
ordering must match, with no overflow or device replacement. API-to-receipt
lower bounds use `max(0, receipt − return)` and upper bounds use
`receipt − entry`. Receipt may precede the API return, so the record reports
API call duration and downstream receipt as separate measurements.

## Observed paces and stage distributions

All table values are milliseconds, rounded to four decimals from the evidence.
Percentiles use nearest rank. With 24 samples, p99 is the observed maximum.
The reducer distribution covers the single native marker series shared by
both panels.

| Pace | Count | p50 | p95 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Marker offer interval, 18.4994 Hz | 23 | 46.6053 | 93.2085 | 97.1618 |
| Native capture interval during markers | 27 | 46.5830 | 51.9990 | 54.4030 |
| Native capture interval during telemetry series | 95 | 46.5850 | 47.1480 | 48.0730 |

The telemetry series offered 21.4272 packets/s. The independent native Debug
series offered 65 transitions at 124.5684 Hz.

| Stage | Count | p50 | p95 | p99 |
| --- | ---: | ---: | ---: | ---: |
| Marker native capture → reducer batch | 24 | 1.9830 | 2.5220 | 3.1980 |
| Panel 1 UDP submission → feedback receipt | 24 | 5.5016 | 30.9825 | 41.8930 |
| Panel 1 UDP submission → canvas write | 24 | 5.9654 | 31.3825 | 42.3930 |
| Panel 1 feedback receipt → canvas write | 24 | 0.4000 | 0.6000 | 0.7000 |
| Panel 2 UDP submission → feedback receipt | 24 | 8.0016 | 41.2490 | 41.4465 |
| Panel 2 UDP submission → canvas write | 24 | 8.3779 | 41.5490 | 41.9465 |
| Panel 2 feedback receipt → canvas write | 24 | 0.4000 | 0.5000 | 0.5000 |
| Later native capture → reducer batch | 96 | 1.6990 | 2.5300 | 3.1080 |
| Telemetry submission → projected value, lower bound | 48 | 18.4877 | 37.7083 | 38.5933 |
| Telemetry submission → projected value, upper bound | 48 | 18.7649 | 37.9855 | 38.8705 |
| Telemetry notification → inspection request | 48 | 0.0000 | 0.1000 | 0.1000 |
| Telemetry inspection request → reply | 48 | 16.7000 | 35.5000 | 36.3000 |
| Telemetry reply → projected value | 48 | 0.2000 | 0.4000 | 0.4000 |
| Native Debug submission → Raw Input | 65 | 2.3234 | 4.8274 | 5.2335 |

Both native timing captures recorded zero sequence gaps. The telemetry-series
cross-clock bracket width was 0.277200 ms. The series offered 48 distinct
values across 96 captured batches.

Slot 1 produced 91 accepted mask changes, matching 91 independent Raw Input
changes. These contain 68 Debug-button edges and 24 panel-button edges. The
shared Stop mask changes both buttons, so the button counts overlap once.

| vJoy stage | Count | p50 | p95 | p99 |
| --- | ---: | ---: | ---: | ---: |
| All masks: API call duration | 91 | 0.0211 | 0.0311 | 0.0437 |
| All masks: API → Raw Input lower bound | 91 | 0.0768 | 0.1024 | 0.3360 |
| All masks: API → Raw Input upper bound | 91 | 0.0990 | 0.1281 | 0.3674 |
| Debug button: API call duration | 68 | 0.0201 | 0.0311 | 0.0437 |
| Debug button: API → Raw Input lower bound | 68 | 0.0737 | 0.0980 | 0.1629 |
| Debug button: API → Raw Input upper bound | 68 | 0.0938 | 0.1280 | 0.1836 |
| Panel button: API call duration | 24 | 0.0261 | 0.0314 | 0.0326 |
| Panel button: API → Raw Input lower bound | 24 | 0.0860 | 0.1035 | 0.3360 |
| Panel button: API → Raw Input upper bound | 24 | 0.1139 | 0.1335 | 0.3674 |

## Budgets, withdrawal and cleanup

The run reported zero software budget misses and zero cleanup errors.
The existing gates include Debug submission-to-Raw-Input p95 ≤20 ms and
p99 ≤50 ms, telemetry projected-value upper-bound p95 ≤100 ms, and panel
receipt-to-canvas p95 ≤150 ms. The vJoy API-stage distributions are diagnostic.

The Debug queue peaked at one pending frame. Both held buttons released
64.7117 ms after Stop submission, and the Raw Input receiver continued for
8,368.0348 ms afterward. MCP Stop replied in 128.6903 ms while the slow
subscriber had been unread for 4,784.4161 ms. Both fast and slow resources
retired, with one slow-reader rotation. Closing previews opened no new preview
subscriptions and issued no preview reads. Pause, active pause, export denial,
packet gaps, stale/frozen ownship, respawn, mission stop and fixture-process
exit withdrawal checks also completed.

The fixture restored its original installation selection. Independent
post-cleanup inspection in `.tmp/dcs198-fourth-cleanup-preflight.log` found no
detected DCS process or profile owner, a disabled companion listener with zero
connections, and free vJoy slots 1–3 with no owner PID. The earlier failed run
`1796350072328` ended at the MCP Stop check. The tables above use the final
passing run.

## Reproduction and artifacts

Build the native app with `--features reactive-qualification`. Launch the
owned private app with `OSG_REACTIVE_QUALIFICATION=1` and an absolute existing
`OSG_VJOY_ACCEPTANCE_TRACE_DIR`. For this run that directory was
`.tmp/dcs198-native-20261204-1ac7d30d5704431baf783d819d511bf6/trace-fourth`.
The runner used the same absolute trace directory, native CDP port 9222, and:

```text
OSG_DCS_PHYSICS_NATIVE=1
OSG_DCS_COMBINED_MCP=1
OSG_DCS_NATIVE_REDUCER_TIMING=1
OSG_DCS_COMBINED_VJOY_PROBE=<absolute .tmp/reactive-integration-20261128/RawInputProbe.exe>
node --test --test-concurrency=1 tests/ui/dcs-physics-native.mjs
```

The local launch recipe is `.tmp/live-fixture-qualification.ps1:23–28`.
The opt-in MCP/non-soak mode plus acceptance trace enables the authored panel
input series. Raw Input receiver source is
[`tests/controller-mapping-m0/RawInputProbe.cs`](../../tests/controller-mapping-m0/RawInputProbe.cs).

| Artifact | SHA-256 |
| --- | --- |
| `src-tauri/target/debug/osg-cockpit.exe` | `f8b837acd7f5a50db19e8d8bdc8bcd53eb9250c1aa60bdf403d2eb733b0a3936` |
| `.research/dcs-physics-native/1796350798970/evidence.json` | `74e851439f0c49db5acfec80610cc5e4d4027b1b85ce963f2daf3cc25dbf1266` |
| `.tmp/reactive-integration-20261128/RawInputProbe.exe` | `07f500af8056f273fb2f16a40b23c51678439b019150e1735f772eadeb86e993` |
| `trace-fourth/vjoy-acceptance-44364.bin` | `802da743082a0997e0daa1cbaeab8706bef60eb463623d6abdf6b31f8f20ddcd` |

The 1,646-byte joined trace contains its eight-byte header and 91 records.
The separate `vjoy-acceptance-9348.bin` is an eight-byte header from the final
reapply and contributes no edges. The evidence JSON retains joined per-edge
timings and per-marker samples. The test consumed the independent receiver
records during execution. See `.tmp/desktop-reactive-qualification-build.log`
for the build and
`.tmp/dcs198-native-20261204-1ac7d30d5704431baf783d819d511bf6/qualification-test.log`
for the TAP results.

This checkpoint qualifies authored local software paths on this Windows rig.
Physical controller capture, USB/CAN transport, remote LAN conditions, touch
hardware, display scan-out, actual DCS consumption and the combined soak
remain open in #198/#199.
