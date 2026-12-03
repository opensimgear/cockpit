# Windows dev Cockpit parity verification

## Operation arguments and credential scope, 3 December 2026

In the Windows dev fixture, the requesting credential received a structured
pending proposal and polled and cancelled it by the original operation ID.
Another write credential received `operation_unknown` on both poll and cancel
and left the original review unchanged. Changing arguments under the original
operation ID returned `operation_conflict`. Exact replay of a separate
approved operation returned its retained result, and the audit contained one
proposal, one approval, and one completion for that operation.

The native desktop settings fixture and parity guard coverage thresholds
passed.

## Approval activity and sensitive fields, 3 December 2026

The running Windows dev Cockpit recorded proposal, approval, and completion
for a desktop-output settings request from an authenticated MCP client. The
same audit linked a controlled ACP profile deletion's proposal and declined
decision, and a separate proposal, approval, and completion. The fixtures
matched the exact target, operation, and proposal in the Activity records.
Those records omitted the original MCP bearer token, ACP prompts, and the
fixture prompt marker. The shared audit formatter writes the workflow,
operation and proposal IDs, target identity, and applicable revision.

The native desktop settings fixture, full controlled ACP fixture, and parity
coverage gate passed. The ACP keyboard check also accounts for draft reset
while the fixture switches provider connections.

## Provider switch and adapter disconnect, 3 December 2026

Two controlled Claude ACP turns each requested deletion of a separate saved
profile in Ask mode. In the first turn, selecting the controlled Codex
provider retired the Claude adapter and dismissed its pending review. In the
second, the fixture interrupted the exact Claude adapter process, and the
same review dismissal was observed. Both cases refused a late desktop
approval and preserved the target's saved revision. The profiles were removed
in fixture cleanup.

The full `tests/ui/mcp-acp-assistant-native.mjs` fixture passed against the
running Windows dev Cockpit with `OSG_MCP_ACP_ASSISTANT_NATIVE=1`, controlled
adapters on PATH and an isolated SQLite database. The parity guard and its
coverage gate also passed. This exercises the installed-adapter integration
through controlled executables.

## Pending approval across process interruption, 3 December 2026

The running Windows dev Cockpit showed a pending desktop-output settings
review. The fixture interrupted that exact process, then relaunched Cockpit
against the same disposable database. The same credential found a `stale`
receipt with the original proposal ID. Exact replay returned `approval_stale`,
the late desktop approval was refused, and the settings and revision were
unchanged. A new operation obtained a distinct review and could be cancelled.

A preliminary ordinary window-close attempt recorded a desktop decline
before exit and returned a `rejected` receipt on relaunch. The interruption
fixture therefore verifies recovery of a review that was still pending.

Run `node --test tests/ui/mcp-approval-restart-native.mjs` with
`OSG_MCP_APPROVAL_RESTART_NATIVE=1`, an isolated `OSG_SQLITE_DATABASE`, and a free
`OSG_NATIVE_CDP_URL` configured in `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`. The
fixture starts both native processes and expects the dev UI on port 1420.
The native fixture and parity guard coverage thresholds passed.

## Listener disablement during approval, 3 December 2026

The running Windows dev Cockpit dismissed a pending desktop-output settings
review when the MCP listener was disabled. After re-enabling the listener,
the SDK reconnected with the same credential and reported the original
operation as `stale`. The desktop refused a late approval, replay returned
`approval_stale`, and the saved settings and revision matched the values
from before disablement. This check is part of
`tests/ui/mcp-desktop-settings-approval-native.mjs` and uses an isolated SQLite
database with `OSG_MCP_DESKTOP_SETTINGS_APPROVAL=1`.

A follow-up in the same fixture revoked the requesting credential while a
separate review was visible. The listener stayed running, the former client
lost access, and the review closed. The desktop refused a late approval.
A fresh read-only credential confirmed the saved settings and revision had
not changed.

## Approval decisions and restore receipts, 2 December 2026

Reran the original shared sequence and inspected the original isolated SQLite
activity audit. The original `rejected` receipt had an `mcp_approval_declined`
event for its exact operation and proposal, recorded 188 ms before the restore
completion event. The source of that desktop input was not captured. The shared
rerun returned `stale` for the pending proposal.

The expanded `tests/ui/mcp-restore-fence-native.mjs` now matches the exact review
and checks both receipts in one native restore. It deliberately declines one
credential proposal through the desktop UI, leaves a second proposal pending,
then verifies that restore preserves the first `approval_rejected` receipt,
retires the second as `approval_stale`, and rejects a late approval. The test
passed in the running dev Cockpit.

The running `tests/ui/mcp-acp-assistant-native.mjs` fixture exercised both
destructive decisions in Ask mode. The controlled Claude ACP fixture requested
a profile deletion in each turn. The desktop's **Keep profile** decision
preserved the saved revision and the replay returned `approval_rejected`.
**Delete profile** removed the exact target and the replay returned the retained
success. Both proposals rejected a second approval. This used disposable data
and a controlled ACP adapter.

## Approval and MCP software parity, 2 December 2026

Tested the Windows dev Cockpit at `87d87c17` with Vite, WebView2, disposable SQLite
databases, and MCP SDK 1.32.1. The native executable SHA-256 was
`25ebb69e9da0b2bc343d204791e8a1bd5d38ac71c4f2ed9e7c8d4fa63d8b6bb1`.

| Running Cockpit scenario | Observed result |
| --- | --- |
| Direct MCP and UI parity | The SDK found 253 write-scope and 104 read-scope tools. Native UI and MCP agreed on resource and profile data, the saved profile graph, applied ownership, and preference revisions. Stale editor writes failed. A discarded save reply was recovered after reconnect without a duplicate commit. Credential rotation and revocation retired prior access. |
| External MCP review | A profile deletion stayed pending until cancelled, and the saved revision stayed intact. The desktop-output settings test rejected caller-supplied confirmation and a stale revision. It verified cancellation, rejected reuse of the cancelled review, then approved a separate operation via the desktop button and read back its committed settings. |
| Profile and runtime isolation | Prepared-draft discard preserved the saved library and active owner. Profile selection preserved applied ownership. Reset rejected a read-only caller, preserved the library after denial, rejected a review made stale by a concurrent edit, and committed an approved reset once. Urgent Stop remained available after the ordinary operation ledger filled. |
| Restore fencing | An isolated restore retired a pending credential review, rejected its late approval, and let a new restart review be cancelled. |
| ACP and direct MCP | Controlled fixtures exercised Claude, Codex, Gemini, OpenCode, and Pi. Auto saved a routine prepared profile before classifying a deletion. Its native review appeared and Stop left the saved profile intact. The fixture also exercised Yolo and verified that direct MCP profile reads with the Assistant disabled launched no ACP process. |

The direct run used `tests/ui/mcp-native.mjs` with `OSG_MCP_UI_PREFERENCES_ACCEPTANCE=1`.
The ACP and desktop-output runs used `mcp-acp-assistant-native.mjs` and
`mcp-desktop-settings-approval-native.mjs` under `tests/ui/`, with
`OSG_MCP_ACP_ASSISTANT_NATIVE=1` and `OSG_MCP_DESKTOP_SETTINGS_APPROVAL=1`.
The focused follow-up enabled `OSG_MCP_PREPARED_PROFILE_DISCARD_NATIVE`,
`OSG_MCP_PROFILE_SELECT_NATIVE`, `OSG_MCP_PROFILE_RESET_NATIVE`, and
`OSG_MCP_URGENT_LEDGER` for their corresponding tests. Run
`mcp-restore-fence-native.mjs` under `OSG_MCP_RESTORE_FENCE=1` on its own
disposable Cockpit. Restore leaves the runtime stopped until restart.

The initial shared run left the listener enabled before prepared-draft discard and ran
urgent Stop after restore had stopped the runtime. In that run the restore receipt
also returned `rejected` instead of `stale`. The focused approval group passed
after a fresh start, and the restore test passed separately on a fresh database.

The parity guard passed for 78 workflows, 1,318 action anchors, and 39 behavioral
contracts. Its checker tests passed the coverage gate with 98.91% line, 82.44%
branch, and 90.48% function coverage. This run covers representative workflows.
Full behavioral parity, live signed-in Claude, packaged desktop, and physical-device
qualification remain open. The controlled embedded ACP approval and denial results
are recorded above.

## Windows dev Cockpit parity audit, 28 November 2026

The source audit used committed `3f4dbe696efbd00129f0b4acef3d5fddce5af47f`. The live check used
the workspace's built debug executable with its running Vite server on port 1420, WebView2 on loopback
port 9227, and its normal development SQLite namespace. The live frontend included local work in
progress. Its profile inspector, desktop/processing/virtual editors, signal lanes and navigation had
changed action handlers. Those edits belong to a subsequent source review when they land.

## Observed outcomes

| Check | Result |
| --- | --- |
| Authenticated discovery | SDK 1.32.1 connected to Cockpit 0.1.0. Configure exposed 150 tools and read-only exposed 59. A separate fresh Configure session enumerated all pages. Its names exactly matched the audited source catalogue, including generated companion USB operations. |
| Credential administration | SDK-created reader, rotation and revocation reflected the same native revision. The retired credential lost access. The rendered settings showed credential metadata and hid the issued secrets. |
| Editing and activation | MCP edits reached the mounted editor. Stale dirty save failed. The native editor commit reached MCP. The suite created and saved a wired three-node profile, verified the native compiler result, reconciled a lost reply and checked exact activation ownership. |
| Resource and game discovery | Exact resource-port metadata agreed between native inspection and MCP. The SDK paged the processing and game vehicle catalogues. |
| Designer and companion publication | Designer revision stream agreed with the read snapshot. Read access excluded the publication write. The Configure client created and cancelled a pairing offer, uploaded with exact chunk offsets, committed and replayed the same operation. Native host state matched and stale prune was rejected. |
| Preferences | An SDK theme change appeared in the mounted Cockpit at the committed SQLite revision. Stale writes failed and the original preference was restored. |

The maintained entry point was `node --test tests/ui/mcp-native.mjs` with
`OSG_MCP_COMPANION_ACCEPTANCE=1` and `OSG_MCP_UI_PREFERENCES_ACCEPTANCE=1`. The first run reached the
native disabled-listener guard. With the companion listener enabled on loopback and discovery off, an
intermediate run timed out. The full rerun passed in 37 seconds and the listener returned to disabled.
The suite's Windows evidence recorded completion at 01:10:25 UTC. Only safe aggregate results are
transcribed here. The 30 frontend MCP settings and authorization-guard tests also passed.

The isolated candidate passed the 59 native MCP adapter tests. Its full native library test binary
then passed 2,497 tests on Windows with 19 explicitly ignored. A preceding sandboxed full-suite run
encountered loopback failures and exited with an invalid handle. The host run used the same binary.
The parity check passed for 70 workflows and 1,318 source action anchors. All ten checker regressions
passed, with 98.85% line, 81.67% branch and 89.47% function coverage.

This run verifies representative existing software behaviors. Installer elevation, signed mobile
authentication, physical board flashing, real simulator output and the planned assistant are outside
the executed scenarios. Platform and device qualifications retain their separate acceptance issues.
