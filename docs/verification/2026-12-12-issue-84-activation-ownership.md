# Issue #84: activation compensation after external assignment takeover

## Scope and observation

On macOS arm64, a disposable `NativeFixture` uses the real profile coordinator, native companion host, in-memory simulated peer and temporary persistence. After the incoming profile acquires a companion assignment and the peer enters its delayed baseline, an operator assignment replaces it with a third, independently published panel. The original, incoming and external assignment snapshots are distinct. Activation rejects the lost exact assignment revision, reports `RecoveryNeeded` without an owner, leaves the external assignment unchanged during compensation, and clears both active and pending journal records. No production behavior was changed. The snapshot does not expose the private ownership stamp; the test establishes takeover through the operator command and the coordinator's explicit revision-ownership failure, not a direct stamp comparison.

This extends existing simulated Baseline and Start journal-admission compensation cases and the coordinator's phase-failure matrix. It is not a source-disconnect test, a restart/recovery test, real companion hardware, a physical driver, or game qualification. The remaining #84 selected-rig, lifecycle and source-loss matrix remains open. Browser fixtures remain separately ignored.

## Local checks

- `cargo test --manifest-path src-tauri/Cargo.toml --lib profile_session_host::companion::tests:: -- --test-threads=1`: 21 passed, 0 failed, 2 explicitly ignored (browser prerequisites).
- `cargo test --manifest-path src-tauri/Cargo.toml --lib profile_session::tests:: -- --test-threads=1`: 24 passed, 0 failed, 0 ignored.
- Five repetitions of `cargo test --manifest-path src-tauri/Cargo.toml --lib external_assignment_during_baseline_is_not_overwritten_by_compensation --quiet`: 5/5 passed.
- `pnpm exec nx show projects --affected --base=origin/main`: `native-host`, `native-windows-package`, `native-controllers`; native target query returned the same three. The shared working tree also had unrelated concurrent changes.
- `pnpm test:affected --base=origin/main`: succeeded; Nx reported no tasks run. Direct native checks above were necessary.
- `git diff --check`: passed at the time checked. Rust 1.90.0 emitted existing platform/dead-code and unused warnings. `cargo llvm-cov --version` reported no such command; no coverage measurement or >70% coverage claim is made for this run. Windows and Linux platform checks were not run on this Mac.

The first test draft incorrectly expected assignment snapshots to expose a changed ownership stamp and failed; the final fixture uses a third distinct publication instead and was rerun as above. No issue, commit, push or qualification flag was changed.
