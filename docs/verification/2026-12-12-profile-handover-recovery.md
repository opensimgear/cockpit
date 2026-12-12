# Profile handover and interrupted restoration

## What changed

When replacing a running profile, Cockpit records both owners before it
changes any outputs. Previously, a matching owner token was sufficient to
accept the outgoing copy even if it contradicted the active run's recovery
receipts. A restart during the second restore could also repeat cleanup for
the first owner.

The recovery journal now checks the entire outgoing record against the
active record. A replacement must have a newer generation in the same
session. A rejected preflight can leave a valid gap in that sequence.
When both owners need cleanup, Cockpit first neutralizes both. Once it
restores the incoming run, it records that completion before restoring the
outgoing run. If that write fails, it keeps both sets of receipts and waits
for explicit recovery. A process exit before the completion write can
still require an idempotent retry of the first restore.

## Automated fault tests

On 12 December 2026 a Colima Linux arm64 VM ran the native test library
with Rust 1.90.0. All 207 ordinary profile session and host tests passed.
The three new tests passed ten additional consecutive runs. They use the
real coordinator and SQLite evidence store with a test adapter for the
output effects.

| Interruption or conflict | Observed result |
| --- | --- |
| Contradictory baseline, phase history or program hash, duplicate or older generation, or foreign session | Explicit recovery refused all six cases. The evidence remained byte-for-byte unchanged and neither owner was restored. |
| Journal write failure between restores | Both receipts survived. The second restore did not run until recovery after restart. |
| Forced child process exit inside the second restore | Only the outgoing record remained pending. Reopening started no workers. The prior owners stayed invalid. Explicit recovery restored just the remaining owner, and a second reopen was stopped. |

The same suite also exercised forced process exit in each activation phase,
restart during ordinary deactivation, failed authority revocation and
multiple interrupted recoveries.

The Windows Sandbox run of `osg_cockpit-tests.exe --test-threads=4`
also passed these 207 profile tests, including all three new regressions.
The two browser proofs require separate drivers and remained ignored by
the Windows native runner. The Windows native log SHA-256 was
`05a3eaf2939fd8aeab1aed5f570b6086e26ebdca46b694afd754163de91e8a12`.

The Linux instrumented native run measured 90.83% line coverage in
`profile_session.rs` and 94.34% in `profile_session_journal.rs`. That run
had one failure outside the 207 focused tests. The publication action
fixture reached its two-second deadline before it observed a held setter.
The trace recorded invocation and release before the test had even
constructed the replacement profile. On the same instrumented executable,
the test passed alone, then passed ten further repetitions. All six
publication action tests passed together. A load-sensitive precondition is
plausible. The underlying timing cause remains unconfirmed.

## Real browser checks

The Linux VM used Chromium 156.0.8078.149, Playwright 1.66.0 and Node
24.24.0. The drivers ran separately on the same native executable.
All three final checks had zero page errors.

| Check | Result |
| --- | --- |
| Direct WSS and authored presets | 12 checkpoints passed. Holding unsolicited events until the real resync reply lets the test verify Clear and the returned fresh snapshot independently. |
| Ordinary DCS-BIOS loopback and SharedWorker | 21 checkpoints passed. Exactly two toggle frames reached the worker, one press and one release. Three additional high/low cycles checked the native baseline and both rendered indicator transitions. |
| Explicit renderer stall | 22 checkpoints passed. A 1.5 s DevTools pause produced one additional neutral release after a measured 1,571.6 ms activity gap. No press was replayed. |

After each activation the driver requires the same owner, no fault, no
degradation and a known 9,000 ft sample in one native inspection. The
acknowledgement itself can precede process validation and the first pair
of advancing export frames. Initial attempts exposed this ordering and
a race between local visual reset and new unsolicited feedback.

Under concurrent compilation and test load, earlier ordinary checks also
observed transient stale telemetry and additional neutral releases after
measured page activity gaps of 1.37–3.13 seconds. The ordinary driver still
fails on any extra frame. Only the explicit stall run accepts a further
neutral release, and requires a separate measured gap exceeding one second
for each. Five timing tests passed with 100% line, branch and function
coverage. The timing figures remain diagnostics from a short VM run.

| Scenario | Interval | Samples | p50 ms | p95 ms | p99 ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Ordinary | Worker to page | 105 | 0.3 | 51.1 | 114.9 |
| Ordinary | Page to canvas | 17 | 1.8 | 7.2 | 7.2 |
| Stall | Worker to page | 111 | 0.3 | 61.0 | 159.1 |
| Stall | Page to canvas | 19 | 1.5 | 5.7 | 5.7 |

The protocol fixture supplies the process identity and fixed UDP samples.
These results leave live-game confirmation, physical controller outputs
and hiding, vJoy and display scan-out unqualified.

| Artifact | SHA-256 |
| --- | --- |
| Linux browser proof executable | `8bb5d061301c801125f3b9208da5daff8769097df799c3d57cc62a6cdb200ad3` |
| Authored evidence | `2ef5cebd4087b84e35fd46384e7130324d1869bd0870d5efedaf7f80ba6b1c47` |
| Ordinary DCS protocol evidence | `eabd4f08a5ec85ddd5c5a2f3b7c4593d662f0c61cd34b722559ce40e5a48a3c2` |
| Explicit stall evidence | `1445d2992e73c5ebb12df45d06a39685846dc7a79001ec48df96ae4f01367232` |

## Reproduction

Use the Linux test environment with an isolated D-Bus session and a
disposable, unlocked Secret Service keyring. Build the browser first and
obtain the native executable path from the Cargo compiler artifact.

```sh
pnpm browser:build
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib --no-run --message-format=json
```

Set `OSG_COMPANION_LIVE_EXE` to that absolute executable path.

```sh
"$OSG_COMPANION_LIVE_EXE" profile_session:: profile_session_host:: --test-threads=4
for run in {1..10}
do
  "$OSG_COMPANION_LIVE_EXE" profile_session::tests::recovery_handoff_tests --test-threads=3 || exit 1
done
"$OSG_COMPANION_LIVE_EXE" profile_session_overrides::publication::tests::native_host::action_tests --test-threads=1
```

Use the [browser and archive prerequisites](2026-12-12-companion-feedback-linux.md#reproduction)
and fresh evidence directories for each driver.

```sh
export OSG_COMPANION_DCS_LIVE_EXE="$OSG_COMPANION_LIVE_EXE"
node --test tests/ui/profile-companion-live.mjs
node --test tests/ui/profile-companion-dcs-live.mjs
OSG_COMPANION_DCS_OVERLOAD=1 node --test tests/ui/profile-companion-dcs-live.mjs
node --experimental-test-coverage --test-coverage-include=tests/ui/profile-companion-timing.mjs --test-coverage-lines=71 --test-coverage-branches=71 --test-coverage-functions=71 --test tests/ui/profile-companion-timing.test.mjs
```
