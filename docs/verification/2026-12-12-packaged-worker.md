# US and German keyboard input from the Windows packages

The [Windows Sandbox check](../../scripts/windows-preview-sandbox.ps1)
launched the private worker in the actual portable and NSIS executables.
The [receiver](../../crates/desktop-output/examples/support/sandbox_layouts.rs)
was a separate test program. It had its own foreground window, input queue
and application scope. Neither package contained the receiver.

## What ran

Windows 11 x64 Sandbox on a 26100 host had networking, clipboard redirection
and peripheral redirection disabled. The installer ran silently inside the
guest. The test rejected vJoy and HidHide service entries or driver files.
The parent used the shipping protocol and each worker had to acquire the
native session lock. A second worker had to fail with the lock diagnostic.

For each keyboard layout the two packages targeted **the same window**,
one worker at a time. The receiver checked foreground ownership, executable
identity, keyboard layout, delivery counts, marked scan codes, extended flags,
edge order and translated characters. Each worker stopped twice without
leaving a run, uncertain cleanup or a held control.

| Input | US 00000409 | German 00000407 |
| --- | --- | --- |
| Two sources hold scan 0x15, then release in order | One down, one up, `y` | One down, one up, `z` |
| Right arrow | Extended 0x4d down and up | Extended 0x4d down and up |
| Right Alt with Q | Outside this case | Extended 0x38, 0x10, reverse releases, `@` |

Two additional independent launches for each package pressed A. Closing the
parent channel without Stop produced one matching release. In the other
run the parent kept the pipe open and stopped renewing the 250 ms lease.
The receiver observed the release before the next request, the expired
owner could not renew, and a final Stop caused no duplicate release.
No key was sent to the host. The packages opened no workspace during these
checks. Both packages subsequently launched twice and the guest uninstalled
the NSIS copy without losing the portable database.

## Evidence and limits

The two-layout check passed twice in fresh guests. A further guest passed
with both interrupted holds enabled. These are the SHA-256 digests of the
expanded receiver and its small deterministic results.

| File | SHA-256 |
| --- | --- |
| `native_receiver.exe` | `87e4bd1acf3a2f9ede3acd2237b7ff94295efc71398496f179b29234503d9bd3` |
| `portable-layouts.json` | `fdfe6337e790a9b6e9b29b27b668718fef09fd7e91cc75338805ac192c24348c` |
| `installed-layouts.json` | `4b6cccba22f4f207461393412adf2a323424cce64c94e7f091044a9e89e4f416` |

Earlier attempts exposed a missing MSVC runtime for the test receiver and
transient installer foreground ownership. The script stages the runtime
only alongside the receiver. The receiver takes focus before activation.
Any loss of the target during an input check fails the test.

**Original failure after the first receiver exited.** With a new foreground
receiver for each package, the second process reported the German layout
and received every expected scan code, but translated the first key to
`y` and produced no `@`. Reversing the package order reversed which package
failed. Registering both input languages in the guest did not resolve it.
Another guest repeated both packages in a second receiver process,
restoring the original layout without unloading the German layout.
The first pair succeeded, then the second process received the same
scan codes and emitted only character 121. Leaving the layout loaded
did not resolve the failure.
The same-window test isolates the package comparison. It gives no evidence
that a second process will translate keys correctly across a focus change.
The [follow-up test](2026-12-13-automated-acceptance.md) kept the first
receiver alive until the second acquired focus. Both receivers then passed.
The forced-focus failure above remains unresolved.

These results cover a private worker, ordinary target, two synthetic input
owners and the specified layouts. They do not measure physical latency,
game response, process death between submission and acknowledgment, setup
under elevation or a signed upgrade. See the [release assessment](2026-12-12-go-live.md).

## Repeat

Run on an idle Windows Sandbox host in a scratch checkout with both packages
and their SHA256SUMS already built. The receiver option is explicit. Without
it, the script exercises startup, worker handshakes, storage and uninstall
without submitting input. The script prints the guest results directory. With a receiver it now checks
both packages twice across a change in foreground process. The optional
`-CheckWorkerRecovery` adds fault injection in the debug receiver only.

```powershell
$env:CARGO_TARGET_DIR = "$PWD\.research\target"
$env:CARGO_PROFILE_DEV_DEBUG = '0'
cargo build --locked --manifest-path crates/desktop-output/Cargo.toml --example native_receiver
pwsh -NoProfile -NonInteractive -File scripts\windows-preview-sandbox.ps1 -Artifacts .research\windows-release\artifacts -Scratch .research -Receiver .research\target\debug\examples\native_receiver.exe -CheckWorkerRecovery
```
