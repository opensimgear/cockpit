# Windows preview after the upstream refactor, 13 December 2026

**Hold the release.** The [issue assessment](2026-12-12-go-live.md)
still applies. A fresh read of all 197 project items at 00:03 CET found no
change in status, title or issue text. All 16 In progress issues and the
one In review issue still have open acceptance criteria.

## What changed

While the previous integration ran, upstream advanced to
`70a2603598c07c7da697add5b27cdf55739fe043`. Of the 189 changed files
in the previous frozen snapshot, 87 were byte-identical on the new base,
39 also had upstream edits, and 63 were absent or unchanged upstream.
The prior package still identifies that earlier snapshot.

A separate checkout in Colima kept the new structure for browser workers,
profile models, game metadata and settings. It retained the upstream
credential test fixture and sequential rule cache check. It carried forward
the assignment review and publication changes, HID recording fixes, profile
recovery checkpoints, package checks and the corrected reconnect assertion.
The local checkout, its index and the remote project were left in place.

The Windows source snapshot contained 87 changed files at tree
`d134a227cb76ac8524975ade79449fe191956b2d`. Its source and two web bundles
had archive SHA-256
`d42a06a48d6049b140d583a5cbb4c87bdc258785b54b052ac8f1bb3d67526948`.
The portable ZIP and NSIS setup are unsigned 0.1.1-alpha development
packages. All input delivery and installer tests were confined to
disconnected Windows Sandbox guests.

## Linux VM

Nx found 13 affected projects, 11 with native targets. The selected
`shell-fe` test passed uncached. Both web bundles built with `pnpm ui:build`.
The separate companion service run passed all 293 tests, including its
keyring check, and measured 94.50% line coverage. The desktop output
crate passed 160 tests.

The native host passed 2,969 tests in 192.57 seconds with ten opt-in
cases outside this invocation. The direct unassign and reconnect tests
both passed. LLVM measured 86.82% lines across the same 23 host files as
the [previous run](2026-12-12-go-live.md#coverage). The lowest result was
70.70% for companion host commands. The service and host percentages
cover different sets of files.

Colima's container ran 327 controller tests successfully and failed four
Linux namespace checks. One load test was outside this debug invocation.
The namespace checks include parent exit, launch cancellation and the
set of devices available to the isolated application.

The same archive ran inside a dedicated Ubuntu guest. All 325 ordinary
cases and all six namespace checks passed, including the four failures
above. The instrumented run repeated those results. The lowest line
coverage among the 74 measured production modules was 71.31%. The
separate optimized load test passed in 121.05 seconds with 480,000
reports across the fast and stalled phases. The four fast
readers received 240,000 synthetic reports at 5.352–6.199 ms p99.
These are input-pipeline timings. They exclude physical and game latency.

The working directories were private scratch checkouts. The host and
companion library tests ran in separate D-Bus sessions with fresh temporary
keyrings. The instrumented library build used `cargo rustc --profile test
--lib --message-format=json -- -C instrument-coverage` with the relevant
locked manifest. The test binary ran with two threads for the host and
three threads plus `--include-ignored` for the service. Each run used a
fresh LLVM profile directory.

```sh
pnpm install --frozen-lockfile
pnpm exec nx show projects --affected --base=origin/main
pnpm exec nx show projects --affected --base=origin/main --withTarget=native
NX_PARALLEL=1 pnpm test:affected --base=origin/main
pnpm ui:build
cargo test --locked --manifest-path crates/desktop-output/Cargo.toml --all-targets --no-fail-fast
cargo test --locked --manifest-path crates/controller-input/Cargo.toml --all-targets --no-fail-fast
```

## Assistant parity

The refactor moved typed profile commands, game metadata handlers and
several UI callbacks. The first parity run reported 47 unmapped actions
and a stale game filter test reference. Each moved action now maps to
one registration. The original 1,318 anchors are intact. The guard checks
78 workflows and 67 behavioral contracts, including the distinction
between private desktop views and actions available to external clients.
All 13 guard tests, 131 focused JavaScript checks and 19 referenced
native tests passed. Guard script coverage was 98.94% lines, 83.33%
branches and 90.48% functions. The [Assistant evidence](2026-12-12-linux-mcp-approvals.md)
records individual checks. Registration does not prove complete workflow
equivalence across providers.

## Windows Sandbox

The build used the [same packaging commands and isolation](2026-12-12-go-live.md#unsigned-x64-artifacts).
Both checksums matched after transfer. One guest passed 217 desktop-output
tests, 295 companion-service tests and 371 controller-input tests. It
excluded the two-minute load test in debug mode.

| File | SHA-256 |
| --- | --- |
| `OpenSimGear-Cockpit_0.1.1-alpha_windows_x64-portable.zip` | `b42ff338d7138f180f46764d206ea2464ed174d9a2507e51a808b6d6e2d19430` |
| `OpenSimGear-Cockpit_0.1.1-alpha_windows_x64-setup.exe` | `7b03835102b5ec8cb33bee86cc61a7bf6b426e1c2dff7dc14f736da9f411ed44` |

The first native host run passed 3,042 tests and failed five game
discovery cases. The temporary directory fixture lacked the verbatim
Windows path prefix and retained mixed separators. Discovery canonicalizes
the selected path. The fixture now canonicalizes its private root too,
keeping automatic cleanup and all strict path checks. Only tests,
contract inventories and evidence notes changed after building the
packages.

The corrected Windows host suite passed 3,047 tests in 122.99 seconds
with 20 child or opt-in cases excluded. Five of those cases ran separately
and passed in 12.27 seconds. They cover pinned DCS-BIOS archives, the
private game-page producers, WMI notifications and child exit handling.
The host log SHA-256 is
`eb9a196661f50f733a6b2b70723a93f9fcc6299cd3164e1121a90549d6831413`.
The second complete Linux run passed 2,969 tests in 186.18 seconds after
the same fixture change and repeated the original coverage figures.

Two independent guests passed the [packaged worker and layout check](2026-12-12-packaged-worker.md).
Each guest verified six handshakes, the shared keyboard hold, German
AltGr and US characters, extended keys, pipe closure, lease expiry and
rejection of stale renewals. Both executables started twice. The installed
copy was removed and the portable database survived. Both runs produced
the same layout hashes as the preceding build. The guest receipt hashes
were `1107af45c9f8b498be0c9c5f951414393afac3e0a87fa2452cce0b59b0260d91`
and `ab9fcf157fcf7857cf7eb22e068bb0b4e8f82d1b20b012b3d4282123cf72a958`.
The guest checks used a single foreground receiver for both packages.
A [later two-process run](2026-12-13-automated-acceptance.md) passed after
a controlled foreground handoff. Forced focus after the first receiver exits
still has a translation failure.

No signing, production release, optional driver installation or live
simulator qualification was performed. The [operator and physical device
requirements](2026-12-12-go-live.md#what-blocks-fully-automated-closure)
remain open even though the automated VM checks above passed.
