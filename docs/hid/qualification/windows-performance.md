# Windows physical HID qualification — 28 November 2026

This is a physical workload observation, not a complete H9 pass. The synthetic
four-interface 4,000 reports/s workload runs separately from the GUI process.

The running debug Cockpit used Windows 10.0.26200.0 and the attached VKBSim
T-Rudder (VID 0x231d, PID 0x011f), with no requested physical actuation. The
executable was 117,917,696 bytes, SHA-256
`EB402B6360653E1E5D586BECB5C1F8D7611B75939E92C5DC9A08921F8D738A45`.
Its last-write time was 18:20:57 local. Its precise compiled revision could not be
established; the workspace contained pre-existing changes. It was an unbundled
debug executable with the running Vite frontend, not a packaged release.

Temporary read and write credentials authenticated every HID operation over HTTP
MCP. CDP provisioned credentials and drove the real Debug inspector. No synthetic
report was injected into this process. Essential hardware provenance, timing
percentiles, retained ranges, and recording status aggregates are in
[windows-performance.json](windows-performance.json).

| Observation | Recording | Full recorder |
| --- | ---: | ---: |
| Actual workload duration | 60.025 s | 45.078 s |
| Fast-reader reports / observable gaps | 750 / 0 | 562 / 0 |
| MCP report-page RTT p50 / p95 / p99 | 52.50 / 58.37 / 71.21 ms | 52.28 / 58.83 / 66.23 ms |
| Inspector Read click-to-render p50 / p95 / p99 | 81.7 / 94.9 / 101.8 ms | 83.8 / 93.9 / 101.0 ms |
| Inspector interaction samples | 66 | 49 |
| Independent recording Stop RTT | 42.60 ms | 35.57 ms |
| Recorder final records / bytes | 756 / 1,518,906 | 32 / 68,750 |
| Recorder terminal reason | stopped | capacity |

UI timing starts immediately before clicking Read capture and ends after the
completed report pane and one animation frame. Both observed p99 values exceed
the 100 ms target slightly. MCP RTT includes HTTP, native service, serialization,
and client handling; it is **not** receive-to-native-reader latency. The native
receipt clock and Node clock were not calibrated, so that latency remains unknown
for this physical run. The observed report rate was about 12.5/s.

Each phase accounted for every sequence from its starting cursor through its last
returned native watermark. The recorder seals independently, so its final count
can extend beyond the fast reader's last watermark. With a 32-record recorder
limit, capacity was explicit and subsequent acquisition and fast reads continued.
The deliberately stale cursor did not expire: the complete run retained fewer
than 4,096 reports. This physical run therefore does not demonstrate overflow
loss, global queue saturation, or full 64 MiB capacity. Those require the synthetic
qualification. Reply/page limits and one-second Stop bounds passed.

An in-run process sample showed working set 127,832,064 bytes and private memory
48,926,720 bytes. This is one sample, not a memory peak or proof of bounded process
memory. Queue allocator high-water marks are not exposed through MCP.

A separate read-only SQLite connection observed `PRAGMA data_version` on the
same connection before and after 151 real reports (12.04 seconds), after device
inspection and opening had completed. The value stayed at 2; no other connection
committed during that window. The database contained 17 tables. This is direct
evidence against per-report SQL persistence in that interval, not a statement
about all possible background activity. `hid-qualification-sql.mjs` reproduces
this observation; set `OSG_PYTHON` to a real Python interpreter when `python`
resolves to the Windows Store alias. Per-table fingerprints are compared only
when a commit counter change is found. Set `OSG_SQLITE_DATABASE` to the exact
database used by that running app. The observer opens it in SQLite read-only mode.

A second observation used the extracted portable package and its isolated database.
Across 151 reports in 12.07 seconds, data_version advanced from 2 to 3. The
changed table fingerprints were confined to activity events, their identity and
search-index tables, and sqlite_sequence. This run had background activity writes.
The dev run above provides the zero-commit interval.

Existing live checks:

- `controller-hid-native.mjs` initially failed after successful physical capture,
  UI/MCP same-sequence byte comparison, recording/export/import, and explicit GET.
  Its failure was `Missing reopened generation` after imported replay was closed
  and UI Open was selected (line 209). Diagnostics proved that the global button
  selector clicked vJoy Open while HID Open was temporarily disabled. Excluding
  the vJoy subtree fixed the harness; the full native test then passed in 5.41 s,
  including generation replacement, credential cleanup, and physical packet parity.
- `controller-hid-replay-native.mjs` passed all authored replay domains in the real
  inspector (79.70 s).
- `vjoy-debug-native.mjs` passed (2.51 s). Installed slot capture was unavailable:
  slot 1 was free but did not meet the force-feedback-capable requirement. This
  result proves offline decoding and installed-slot outcomes, not real callbacks.

Reproduction requires a running native dev Cockpit with CDP and explicit selection:

```powershell
$env:OSG_NATIVE_CDP_URL='http://127.0.0.1:9229'
$env:OSG_HID_INTERFACE_ID='<exact inspected interface ID>'
node tests/ui/hid-qualification-native.mjs
```

The script opens only that interface, collects 60 seconds with recording and
45 seconds with a full small recorder, closes its generation, revokes temporary
credentials, and restores MCP settings. Output defaults to `.tmp/h187-physical.json`.
