# Additional automated acceptance, 13 December 2026

**Release remains on hold.** The [board assessment](2026-12-12-go-live.md)
identifies the work that still needs a rig, operator, credentials, running games
or signed builds. Another read of all 197 project items at 00:26 CET found the
same titles, descriptions and statuses. The first deliverable is assumed to be
the unsigned Windows x64 development preview. No issue was closed.

This run extends the [upstream integration](2026-12-13-upstream-preview.md)
based on `70a2603598c07c7da697add5b27cdf55739fe043`. The two unsigned packages
and their hashes are unchanged. The additional changes cover tests, a debug
receiver, test launchers and documentation. No production binary or permission
gate changed during this follow-up.

## Windows output and cleanup

Two fresh Windows Sandbox guests ran the [full package command](2026-12-12-packaged-worker.md#repeat)
with the debug receiver and `-CheckWorkerRecovery`. Networking, clipboard,
printer redirection, audio input and video input were disabled. Neither
vJoy nor HidHide was present.
Each guest passed four launches, six worker handshakes, the install and
uninstall checks and the following two distinct experiments.

* **Packaged executables.** The portable and installed workers each ran once
  in each of two receiver processes. The first receiver stayed alive and
  pumped messages while its child took focus. The receiver checked foreground
  identity, active window, keyboard focus and the previous target's loss of
  eligibility. Both processes received `y` on US and `z`, `@` on German,
  plus the extended right arrow. Shared holds produced one press and release.
  Closing the worker pipe released the key before the lease deadline. The
  separate expiry run observed one release before Stop and rejected renewal.
* **Debug worker.** Three Stop and reacquire cycles checked same-session
  exclusion, an unchanged SQLite record and revision on repeated Stop,
  journal ownership and lock release. After foreground loss the receivers
  counted one marked key release and one marked mouse release between them.
  Returning to the original target still required a fresh neutral baseline.
  Rearming produced one confirmed A press and release. A parent exiting
  with code 87 left one observed C press and release and a blocked restart.
  A worker exiting after sending D but before acknowledging it left one
  observed press with no release, a possible hold and blocked replay.
  Explicit recovery produced exactly one release. Fault injection ran only
  in the debug worker. Both game and production qualification remained false.

| Windows Sandbox guest | Foreground process IDs | SHA-256 of result.json |
| --- | --- | --- |
| `8f27e4a0-60b2-49e7-bc7a-8bfa01062519` | 8364 → 8236 | `3f3926b3960f242f38a46093ad25da582808ab0ed6e06d62d316a78708c2b2ca` |
| `cf90b0a4-2291-43aa-878e-a002f2b5be73` | 8356 → 8292 | `f4150f906c888a89641362c14b3348c5cfa6791eb4bdc568ffeb452b20d7962f` |

The debug receiver SHA-256 was
`54c88fe722deec06183094e51d13e106322e04ae37fb108d0d5d99e53fbbe47a`.

**Forced focus still fails.** When the original receiver had already exited,
a separately launched process that forced focus reported the German layout
for both target and foreground threads. Its scan mapping predicted Z but it
received Y and no @. Keeping the original receiver alive exercises an ordinary
foreground transition. It does not resolve the separate forced-focus behavior.
Real games, elevated targets, lock and sleep transitions, physical overlap
and end-to-end latency still require separate evidence for
[#100](https://github.com/opensimgear/cockpit/issues/100) and
[#104](https://github.com/opensimgear/cockpit/issues/104).

## Additional workflows

| Area | Automated result |
| --- | --- |
| [Profile ownership and recovery](2026-12-13-companion-process-recovery.md) | Four process interruptions covered initial assignment before neutral input, an active hold, a newer operator assignment and a failure after restore. A second reopen confirmed no stale owner or input. Windows and Linux also passed with their native credential stores. |
| [Independent Android clients](2026-12-13-android-peer-isolation.md) | Two Android 14 emulators passed all 11 checks twice with roles reversed. The original 14 checks also passed. Losing one process left the other responsive. The profile blocked independent revocation while active. Standalone revocation then removed just the selected client. One earlier pairing-offer failure remains unexplained. |
| [Assistant lifecycle](2026-12-13-assistant-lifecycle.md) | All five Linux native WebKit scenarios passed. Cancellation and urgent Stop worked with all 128 ordinary slots occupied. Late approval after restart caused no settings change. Navigation retained the chat draft and running turn. These runs used a controlled adapter. |

## Rerun and coverage

The [Linux VM commands](2026-12-13-upstream-preview.md#linux-vm) identified
13 affected projects and 11 native projects. The selected Nx test passed
uncached. `node scripts/mcp-parity/check.mjs` checked 78 workflows, 1,318
action anchors and 67 behavioral contracts. Static parity cannot verify each
operation against a real game or physical device.

The desktop output crate passed 160 tests. The instrumented Linux host
passed 2,970 tests with ten ignored. Line coverage was 86.82% over the
23 measured host files. The lowest was 70.70% for companion host commands.
A fresh Windows Sandbox guest passed 3,048 host tests with 20 ignored and
ran the new process recovery test again with native protection enabled.
The ignored counts refer to these default invocations. Separate opt-in
results are recorded in the [previous run](2026-12-13-upstream-preview.md#windows-sandbox).

Build the Windows test executable offline with generated web assets and the
locked dependencies available. In a fresh guest, extract the checkout at
the same build path and place the generated test executable in `src-tauri`
as `osg_cockpit-tests.exe`. Put Python 3 on the guest PATH.

```powershell
cargo test --no-run --locked --manifest-path src-tauri/Cargo.toml --lib --message-format=json
# In the guest, starting at the checkout root
Set-Location src-tauri
$env:CARGO_MANIFEST_DIR = $PWD.Path
$env:OSG_TEST_PYTHON = (Get-Command python.exe).Source
.\osg_cockpit-tests.exe --test-threads=4
$env:OSG_PROFILE_RESTART_NATIVE_KEYRING = '1'
.\osg_cockpit-tests.exe --test-threads=1 native_companion_process_loss_restores_only_the_recorded_owner
```
