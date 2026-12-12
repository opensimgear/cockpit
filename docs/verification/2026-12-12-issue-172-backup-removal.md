# Issue #172: disposable backup removal approval

On macOS, the native MCP transport test `backup_removal_cancellation_and_approval_preserve_exact_inventory_and_receipts` uses a disposable SQLite database, private backup directory, loopback listener and generated test-only credential. A pending removal leaves the inventory untouched; cancellation retains its terminal state after a simulated late trusted decision and preserves the exact inventory and revision. A separate proposal approved by the native decision seam removes the backup, advances the revision once, and retains the identical result on replay and status readback. This is not a running desktop approval-dialog test or a claim about a real user's credentials or backup paths. No production behavior was changed.

## Overlap and distinction

The existing `backup_restore_cannot_be_authorized_by_mcp_arguments_and_queues_only_after_desktop_decision` covers pending removal becoming stale after an approved restore, plus restart cancellation. The existing gateway `active_backup_cancel_through_tools_fences_commit_and_retains_exact_replays` covers cancellation of an in-progress backup creation. This adds cancellation and successful approval of backup **removal**, not creation or restore.

## Local checks

- `cargo test --manifest-path src-tauri/Cargo.toml backup_removal_cancellation_and_approval_preserve_exact_inventory_and_receipts -- --nocapture`: 1 passed.
- `cargo test --manifest-path src-tauri/Cargo.toml --lib storage_approval_tests -- --nocapture`: 3 passed.
- `cargo test --manifest-path src-tauri/Cargo.toml --lib active_backup_cancel_through_tools_fences_commit_and_retains_exact_replays -- --nocapture`: 1 passed.
- `pnpm exec nx show projects --affected --base=origin/main` and `pnpm exec nx show projects --affected --withTarget=native --base=origin/main`: native-host, native-windows-package and native-controllers; `pnpm test:affected --base=origin/main` reported no tasks. Concurrent unrelated working-tree changes existed at verification time.
- `git diff --check`: passed at the time checked. Cargo emitted existing warnings. `cargo llvm-cov --version` reported the command unavailable, so no new coverage percentage is claimed.

## Remaining

Issue #172 remains open: exhaustive execution/admin entry-point review, broader cross-client/run and changed-state/race coverage, lifecycle fencing and honest effect reconciliation, human boundaries, and running desktop/platform qualification are not established by this fixture. A [separate instrumented macOS run](native-approval-and-profile-recovery-macos.md) covered all 220 executable lines of the storage approval test file. This is not a production coverage measurement.
