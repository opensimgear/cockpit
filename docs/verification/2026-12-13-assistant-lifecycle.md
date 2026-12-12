# Assistant cancellation and navigation in the Linux VM

On 13 December 2026 the development build based on `70a26035` and the
go-live changes ran in the ARM64 Linux VM with Debian 12, WebKitGTK
2.50.6, Rust 1.90.0 and Node 24.24.0. This run covers software paths in
[#172](https://github.com/opensimgear/cockpit/issues/172) and
[#175](https://github.com/opensimgear/cockpit/issues/175).

## Repeat

Use the [Linux approval runner](../../scripts/mcp-parity/linux-approvals.py)
from the repository root with the desktop dependencies installed. The
keyboard check requires `xdotool` on the private Xvfb display. Leave
loopback port 1420 available for Vite.

```sh
python3 scripts/mcp-parity/linux-approvals.py approval-restart cancel-under-load assistant-lifecycle urgent-ledger stop-approval
```

The runner builds Cockpit and the controlled ACP adapter. Each scenario
gets its own temporary home, database, D-Bus session, keyring and display.
The relaunch scenarios check the process ID and database path before
interacting with the app. Each interrupts only its own child process.

All five passed with no skips. The final pass reused the binaries the runner
had just built. The existing [urgent ledger](../../tests/ui/mcp-urgent-ledger-native.mjs)
and [desktop Stop](../../tests/ui/mcp-stop-approval-native.mjs) regressions
passed alongside the cases below.

## Approval cancellation and restart

The original Windows request enables desktop output. Linux rejected it
before creating a proposal, as required by the platform gate. Both Linux
cases instead proposed changing the desktop scope while keeping output
disabled. The Windows test still requests enablement.

The [restart test](../../tests/ui/mcp-approval-restart-native.mjs) opened
its first proposal and interrupted the process while approval was pending.
After restart, the old proposal was stale. The native settings were unchanged
and replay could not grant approval.

The second run held a proposal open while its authenticated MCP SDK
client filled the other 127 ordinary ledger slots
with failed attempts to rename an absent profile. Another ordinary write
returned `capacity`. The client could still poll and replay the pending
proposal, cancel it and issue urgent Stop. Those two urgent requests took
91 ms together in this run. Repeating Stop returned the original receipt.
Another ordinary write still returned `capacity`.

After cancellation the dialog disappeared and a delayed approval failed.
The test relaunched Cockpit on the same database. The same credential recovered
the cancelled operation and proposal IDs. Retrying the write returned
`approval_cancelled` and delayed approval still failed. The desktop
settings and revision were unchanged. A fresh operation needed a distinct
proposal. The test cancelled it too.

## Chat and direct MCP

The chat test in `tests/ui/mcp-assistant-lifecycle-native.mjs` started
with the Assistant disabled and no adapter launch. A read-only MCP SDK
client read profile status before enablement, while the panel was hidden,
after the follow-up turn, after each restart and after disablement.
The endpoint and settings revision stayed fixed and the read-only tool
catalogue excluded profile creation.

Using the controlled Claude ACP fixture, Shift+Enter inserted a newline
and Enter started a turn on Profiles. Escape hid the panel during streaming
and returned focus to the toggle. Navigation to Activity left the turn
running. Reopening restored the draft and composer focus. Stop retired
the request and the adapter deliberately emitted late text. The transcript
excluded that text and marked the first turn stopped. The next turn used
Activity as context and received no stopped history. Both turns used the
authenticated native profile status tool. Markdown rendered and native
operations remained collapsed until opened.

Three process restarts restored Auto, Yolo and Ask in turn. No new tool
call ran during mode changes. The composer and conversation started empty
after each restart.

## Scope

The guest had no udev service or AT-SPI accessibility bus. The focus
checks used the actual composer and DOM focus on the virtual display.
Screen reader behavior was outside this run.

The pressure case fills the ordinary receipt quota. It does not measure
throughput under concurrent CPU or HTTP saturation. These runs use the
controlled adapter and an SDK client. Signed-in provider accounts, the
packaged application and physical outputs require separate evidence.
