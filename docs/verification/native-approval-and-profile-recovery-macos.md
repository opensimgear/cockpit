# macOS native regression run: #172, #84, #89

Local working tree based on `643671cc`, Darwin arm64, rustc 1.90.0. Compiled the native test harness with `cargo rustc --locked --manifest-path src-tauri/Cargo.toml --profile test --lib --message-format=json -- -C instrument-coverage`. Ran the resulting executable with filters `storage_approval_tests`, `profile_session::`, and `profile_session_host::companion::tests`, using `--test-threads=1` and a private `LLVM_PROFILE_FILE`. Result: **81 passed, 0 failed, 2 ignored**. The storage tests are under `mcp::transport_tests`, not `mcp::server`; the shorter filter includes all three.

Rust toolchain `llvm-profdata merge -sparse` and `llvm-cov report` measured executable line coverage of these **test files only**:

| File under `src-tauri/src/` | Line coverage |
| --- | ---: |
| `mcp/server/storage_approval_tests.rs` | 220/220 (100%) |
| `profile_session_companion_compensation_tests.rs` | 95.16% (9 of 186 lines missed) |
| `profile_session_restart_qualification_tests.rs` | 46/46 (100%) |

`pnpm test:affected --base=origin/main` selected no check/test/build tasks; the native run above is the verification. Broadening the scope to the entire `mcp::transport_tests::` module produced 29 passes and one failure: `http_resources_tool_results_and_capacity_remain_bounded_and_authenticated` reached its USB flash cancellation assertion, but the native secret service was unavailable instead of reporting that no update was waiting. The storage approval/cancellation checks passed. No credential-store settings or production guards were changed.

A subsequent #89 test exits a separate native test process from inside the simulated host, before control returns to the coordinator. Each activation phase (Overrides, Acquire, Baseline, Visibility, Start) and normal restoration was interrupted in its own disposable directory. Reopening its persisted session required explicit recovery without replaying host effects; a second reopen was stopped. The updated ordinary Cargo run (`cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- storage_approval_tests 'profile_session::' 'profile_session_host::companion::tests' --test-threads=1`) passed 82 with 2 ignored. A fresh instrumented run of the same selection also passed 82 with 2 ignored. Using a separate raw profile per process (`LLVM_PROFILE_FILE` ending in `run-%p.profraw`) and merging all profiles produced 89/89 executable lines in the extended restart fixture, 220/220 in storage approval, and 177/186 in companion compensation: 98.18% combined fixture line coverage. This supersedes the earlier table.

These results do not qualify production-wide coverage, OS approval UI, physical devices, Windows process termination, or a simulator rig.
