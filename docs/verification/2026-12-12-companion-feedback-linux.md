# Browser companion and profile streams in the Linux VM

On 12 December 2026 the automated checks ran in the Colima Linux arm64 VM
with Node 24.24.0, Chromium 156.0.8078.149, an isolated D-Bus session and
an unlocked, disposable Secret Service keyring. The browser and native
processes used loopback only. These results cover software paths in #37,
#85, #188, #195 and #198.

## What ran

- The browser suite passed 82 tests. Svelte reported zero warnings or
  errors. Feedback and transport together covered 98.84% of lines, 86.25%
  of branches and 92.50% of functions. The feedback module alone reached
  100% in all three categories.
- The service coverage run passed 282 service tests and 89 serial tests.
  The lowest coverage entry was 73.61%. The protected-store tampering
  test passed separately. The USB status ordering regression passed 25
  consecutive runs. Linux tests require the same unlocked Secret Service
  setup as the project's Linux workflows.
- The real-browser stall test paired with a temporary HTTPS/WSS listener,
  pressed a compiled toggle and suspended the renderer. The worker released
  held input while the page was suspended. Delayed feedback never displayed
  a current confirmation after resume. The next fresh sample confirmed and
  then expired. Running the same test against the earlier browser reproduced
  the stale confirmation.
- All 21 ordinary native profile companion tests passed. The two ignored
  browser proofs ran explicitly in parallel against the same executable.
  Each used a separate profile, pairing, listener and browser. Each browser
  trusted the verified public key for its own listener.
- The direct socket proof exercised 12 checkpoints. A rendered toggle
  selected authored presets. The test checked compiled text and lamp pixels,
  stale and disconnected feedback, visual reset and resync without input
  replay, reconnect, Stop, reactivation and Default.
- The SharedWorker proof exercised 21 checkpoints. A fixed process identity
  and loopback UDP packets supplied the DCS-BIOS protocol fixture. The real
  reader and native profile converted reported feet to metres and evaluated
  a warning with hysteresis. Two browser clicks fed an independent Boolean
  inverter in that same profile. A change in altitude reached the display
  with the toggle on. Turning it off left the altitude intact. The browser
  emitted exactly those two control edges. The test also checked unknown
  data, frozen and stopped exports, an unrecognized aircraft, a supported
  aircraft switch without a baseline, its new baseline, loss of process
  context, reactivation, Default and Stop.

## Presentation timing

Three consecutive runs passed both browser proofs. Times below
are milliseconds. Worker delivery uses the worker's monotonic send time and
the window's receive time. The page interval starts at the first fresh
warning change and ends when the corresponding RGB565 indicator pixels
reach the canvas. Refreshes cannot restart the timer. The four timing tests
passed with 100% line, branch and function coverage.

| Run | Interval | Samples | p50 | p95 | p99 |
| --- | --- | ---: | ---: | ---: | ---: |
| 1 | Worker to page | 98 | 0.1 | 45.3 | 128.1 |
| 1 | Page to canvas | 12 | 1.8 | 7.8 | 7.8 |
| 2 | Worker to page | 94 | 0.1 | 43.4 | 51.7 |
| 2 | Page to canvas | 11 | 1.5 | 10.6 | 10.6 |
| 3 | Worker to page | 99 | 0.2 | 45.5 | 84.0 |
| 3 | Page to canvas | 12 | 1.4 | 2.9 | 2.9 |

These are short diagnostic runs with screenshots and intentional faults.
The host-reported source age remains a separate field. The fixture requests
25 ms between UDP sends. Actual game cadence, scan-out, hardware response,
vJoy and simulator confirmation remain unmeasured. An earlier run withdrew
the warning at the intermediate hysteresis value. The later runs passed the
same assertion, but occasional transient stale samples were visible in the
trace. This variability remains a qualification risk. A negative-control run
without Secret Service failed protected-store access as expected.

## Reproduction

Use a fresh Linux VM session with the keyring unlocked, UDP 5010 free,
Playwright installed and a Chromium executable. Set `OSG_PLAYWRIGHT_MODULE`
and `OSG_CHROMIUM_EXECUTABLE` for installations outside the project.
Set `OSG_DCS_SETUP_ARCHIVE` to the official v0.11.7 archive. The native test
verifies its 8,234,988 bytes and SHA-256
`3272bc07210fa6c560f115cfb5dc8881accf7af5e7a5e218e2c46e1fd89e3292`.

```sh
pnpm browser:check
pnpm browser:test
pnpm browser-feedback:coverage
pnpm browser:build
node --test tests/ui/dcs-*.test.mjs scripts/reactive/physical-vjoy-timing.test.mjs src/lib/game-telemetry.test.mjs
node --experimental-test-coverage --test-coverage-include=tests/ui/profile-companion-timing.mjs --test-coverage-lines=71 --test-coverage-branches=71 --test-coverage-functions=71 --test tests/ui/profile-companion-timing.test.mjs
python3 scripts/companion-coverage.py --service-only --output-dir .research/companion-coverage --test-threads 3
cargo test --locked --manifest-path crates/companion-service/Cargo.toml --lib -- --ignored
cargo test --locked --manifest-path crates/companion-service/Cargo.toml --test browser_feedback -- --ignored
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib --no-run --message-format=json
```

Set `OSG_COMPANION_LIVE_EXE` to the absolute executable path printed in
the final Cargo compiler artifact. The drivers create unique evidence
directories. Keep native handoff files private because they contain pairing
credentials.

```sh
export OSG_COMPANION_DCS_LIVE_EXE="$OSG_COMPANION_LIVE_EXE"
"$OSG_COMPANION_LIVE_EXE" profile_session_host::companion::tests:: --test-threads=2
node --test tests/ui/profile-companion-live.mjs tests/ui/profile-companion-dcs-live.mjs
```

The native executable for the three timing runs had SHA-256
`d3fabc6b7c85d6d70d6d4b58c41a575722a93c5f808db0470f16edabfbab57c0`.
The first successful bidirectional run produced DCS evidence SHA-256
`7b22acfac87b0bdbfce970c57401db9a17926a0caeaf7d2d1f0a4446921cef0e`
and authored evidence SHA-256
`bffae3f47fb8771189e234161b64ec9a18f06b74d02f2a4da86b0baeb4dd8d94`.

## Profile handover recheck

After the profile handover fix, the unchanged browser proofs passed again
against the coverage-instrumented build. Both browsers completed all 33
checkpoints in total, with zero page errors. The 21 ordinary companion
profile tests and all three handover regression tests also passed.

| Interval | Samples | p50 ms | p95 ms | p99 ms |
| --- | ---: | ---: | ---: | ---: |
| Worker to page | 92 | 0.2 | 46.6 | 88.1 |
| Page to canvas | 11 | 2.0 | 3.4 | 3.4 |

Every feedback message carried a timestamp. No matched transition remained
pending or was cancelled. The software scope and qualification limits above
still apply.

| Artifact | SHA-256 |
| --- | --- |
| Instrumented native executable | `ea975b00293103b4add156d39b2289034ec4a56f063899f0ab4d785803e4962e` |
| DCS protocol evidence | `74e8b15a5461dfc6aeb8f6f89ca76794d47d0c894e7d52b3f02d89d0c02bab36` |
| Authored panel evidence | `b99dd4b221eb4e4d57b55c1d1e9d56097c1c132368011cc734fa683198537bef` |
