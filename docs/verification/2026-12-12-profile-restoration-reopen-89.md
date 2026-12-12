# #89: interrupted restoration and repeated reopen (software fixture)

On macOS 26.6.2 (25G83), at base `643671cc`, the portable coordinator fixture in `src-tauri/src/profile_session_restart_qualification_tests.rs` uses the real coordinator and disposable SQLite-backed recovery evidence with the existing in-memory fake host. No real input, native output, visibility driver, hardware or game is used. No production behavior was changed.

The fake applies a run, then its Stop restoration changes the fake resource back to its captured baseline and returns an uncertain error before durable cleanup. After dropping the coordinator, the test reopens twice against the same fake resource and durable journal. Each reopen reports RecoveryNeeded with no owner or applied snapshot; polling and a blocked Apply make no host calls, and the previous owner is invalid. The first explicit Recover similarly restores the fake baseline but returns an uncertain error: the exact durable bytes remain, and the next reopen is still RecoveryNeeded. The second explicit Recover succeeds; only revoke, neutralize and recovery restoration calls are allowed, and a final reopen is stopped with empty active/pending records and no host calls on poll.

This is an injected error **after the fake restoration effect**, not a killed process or interruption before/during each real restoration operation. Dropping/reconstructing a coordinator is not an OS process restart. The fake's visibility and value are not driver readback, and its call log is not actual command/macro or held-key observation. Existing #89 evidence includes a separate Windows paired-key process interruption and a production-C simulated-peer crash; neither this test nor those narrower cases completes the requested matrix. Actual process termination at each restoration/activation phase, conflict-aware recovery for real resources, no-replay/held-input behavior across applicable backends, and the combined Windows/game/physical scenario remain open.

## Local verification

- `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib profile_session::tests -- --nocapture`: 24 passed, 0 failed, 0 ignored (includes the consolidated new test). Existing platform-specific compiler warnings were emitted.
- `pnpm exec nx show projects --affected --base=origin/main`: `native-host`, `native-windows-package`, `native-controllers`; `pnpm exec nx show projects --affected --withTarget=native --base=origin/main`: same three projects in a different order.
- `pnpm test:affected --base=origin/main`: succeeded; Nx reported no tasks were run. This is not a coverage or full CI result. Native coordinator tests above were run directly.

The current capability gates are unchanged. No issue, commit or push was made.
