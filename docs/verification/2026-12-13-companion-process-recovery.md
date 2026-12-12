# Companion recovery after process loss, 13 December 2026

This automated check covers the companion assignment path in [#89](https://github.com/opensimgear/cockpit/issues/89) and the ownership rules in [#84](https://github.com/opensimgear/cockpit/issues/84). It extends the [profile handover tests](2026-12-12-profile-handover-recovery.md) to a real native profile host and a persistent companion Hub.

## What ran

The test in `src-tauri/src/profile_session_companion_process_tests.rs` launches the same Rust test executable with an exact test name in a private directory for each case. The child pairs a software peer, publishes three distinct revisions of the compiled toggle panel, assigns the original and activates a replacement through the native profile coordinator. The peer exchanges frames directly with the Hub. Its input reaches the native companion provider.

The child exits with code 76 without running Rust destructors. A new Hub, provider, profile host and coordinator then open the persisted state. The recovery process never republishes the panels, pairs the peer again or supplies an input baseline.

| Interruption | Verified after process loss |
| --- | --- |
| The peer opened the assigned panel before sending a neutral baseline | The incoming journal showed Acquire and no Start. Explicit recovery restored the original assignment. |
| The profile was running with a held button | The provider had recorded 1 before exit. On reopen it held no value. Recovery restored the original assignment. |
| An operator assigned a third revision after the active process exited | Recovery preserved the operator's assignment. |
| Restoration succeeded but an injected journal cleanup write failed before exit | The original assignment had already returned. Repeating recovery cleared the outstanding record and kept that assignment. |

All four cases required explicit recovery, rejected the old owner and late input, and blocked another activation. A second reopen found the expected publication hash, a cleared journal, no owner, one offline descriptor and no baseline or held value.

## VM evidence

The Linux arm64 Colima VM used Debian 12 and Rust 1.90.0 on the preview checkout based on `70a26035`. The library test executable had SHA-256 `959f49288376bc1b57c7ee465c4e1824ffceb3cd8466a55a8c03aeef308a350e`.

- The ordinary four-case check passed in 3.92 seconds. It used SQLite with the authenticated test sealer and required no system credentials.
- Three consecutive runs passed in 5.97, 6.35 and 5.54 seconds with a disposable Linux Secret Service session and the native companion store. These used `Hub::open` and `Hub::open_existing`. Linux unit tests keep the profile receipt sealer separate from the companion store.
- The profile session and native profile host groups passed 208 tests in 9.64 seconds with two browser-driver cases excluded. No new ignored test was added.

The Windows x64 test executable passed this same test with the default fixture in the full 3,048-test Windows Sandbox run. A separate invocation with `OSG_PROFILE_RESTART_NATIVE_KEYRING=1` passed again in 3.49 seconds using Windows DPAPI. See the [guest commands](2026-12-13-automated-acceptance.md#rerun-and-coverage).

## Reproduction

From the Cockpit checkout in a test VM, run the ordinary suite with the generated web assets and native build dependencies available.

```bash
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- \
  --test-threads=2 profile_session:: profile_session_host::
```

For native sealing, use a fresh, unlocked disposable Secret Service session in the Linux VM. Each invocation below runs all four interruptions.

```bash
export OSG_PROFILE_RESTART_NATIVE_KEYRING=1
cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- --exact \
  profile_session_host::companion::tests::process_tests::native_companion_process_loss_restores_only_the_recorded_owner \
  --test-threads=1 --nocapture
```

The check covers process termination and recovery of native companion state. Network transport, physical controllers, actual simulators, visibility drivers, other output adapters and machine power loss remain separate qualification tasks.
