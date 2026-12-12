# Native Assistant and MCP approvals on Linux

On 12 December 2026 a Debian arm64 VM ran the development Cockpit with WebKitGTK,
Xvfb, a private D-Bus session and a disposable GNOME keyring. The SDK connected to
the app's loopback MCP listener. A synthetic executable exercised the ACP transport
for Claude, Codex, Gemini, OpenCode and Pi. Each scenario used its own home, SQLite database,
test credentials and Cockpit process. Six approval scenarios ran together.
The five-adapter scenario and two follow-up SDK workflows ran in separate
sessions. All nine passed. The two additional settings and designer scenarios
below also ran in private sessions.

## Reproduce

Use an isolated Linux VM with the repository's Rust and Node toolchains, the
Linux dependencies from [native CI](../../.github/workflows/ci-native.yml),
Python 3, `xvfb` and `xauth`. From the Cockpit checkout, run

```sh
pnpm install --frozen-lockfile
python3 scripts/mcp-parity/linux-approvals.py
```

The runner builds Cockpit and the ACP fixture, starts its own Vite server on
loopback port 1420 and runs eleven scenarios. It uses a private loopback inspector
port per session. A single scenario can be selected by name, for example
`python3 scripts/mcp-parity/linux-approvals.py urgent-ledger`.

| Scenario | Verified behavior |
| --- | --- |
| `stop-approval` | Native Stop invalidated a pending desktop settings proposal. A later approval produced a stale receipt and left the revision unchanged. |
| `desktop-settings-approval` | Linux rejected enabling Windows-only output. Changes to disabled settings exercised stale revisions, changed arguments, cross-credential isolation, cancellation, approval, readback, audit, listener disablement and revocation. |
| `urgent-ledger` | After 128 ordinary receipts, an upload abort succeeded, a backup cancellation reached native job validation and Stop succeeded. Exact retries returned the same results. |
| `adapter-decisions` | For every controlled adapter, Ask declined a deletion and Auto approved a different one through desktop review. Each outcome matched the saved profile, audit and replay. Changing providers retired another pending proposal. |
| `yolo-external-approval` | A synthetic ACP writer request under Yolo opened a desktop review. Decline and replay left credentials unchanged. External MCP still needed review and could read profiles after the Assistant was disabled. |
| `restore-fence` | A queued restore retired a pending credential request and preserved a rejected receipt. A late response could not approve the new restart proposal. The fixture cancelled the restart. |
| `expiry-approval` | The native two-minute deadline elapsed without clock substitution. The review closed and duplicate submissions and late approval preserved the original settings. |
| `prepared-profile-discard` | The SDK edited a mounted profile, verified output and vehicle routes, and distinguished the saved revision from the applied owner during successful and failed replacements. |
| `controller-reassign` | Native approval removed two offline companions from a loopback host. History cleanup preserved an independent USB route. A separate batch stopped between commits. Completed and cancelled receipts survived a process restart. |

Four controlled adapters switched between chat and validation models. Auto
classification ran without an MCP bridge. Pi advertised models but disallowed
switching. The desktop rejected its model change, preserved the revision and
still asked for approval when no classifier was available.

## Mounted Save and offline inventory follow-up

```sh
python3 scripts/mcp-parity/linux-approvals.py prepared-profile-discard controller-reassign
```

The [mounted Save fixture](../../tests/ui/mcp-mounted-active-save.mjs) applied an
output-free copy of Default, saved a prepared rename and verified the applied
owner stayed unchanged. A mounted edit added a mandatory, unassigned device.
Save committed the document and reported failed application. The editor adopted
the new revision, retry returned the same receipt and the previous owner stayed
active. Removing the missing dependency allowed the next Save to replace the run.
The fixture then stopped that profile.

The [cleanup fixture](../../tests/ui/mcp-controller-reassign-native.mjs) used read
and write credentials. It checked credential-bound previews, rejected a blocked
target, cancelled a pending approval and verified ordered results despite a
reversed selection. Two disposable native clients paired over loopback WSS,
exited and were revoked through one approved batch. A [second batch](../../tests/ui/native/cleanup-cancellation.mjs)
observed committed receipts before requesting cancellation of a 48-row cleanup.
The exact number committed varies with scheduling. Both the receipts and native
inventory agreed on the removed prefix and retained suffix, including after
Cockpit restarted and the SDK retried the same operations.

The 25 native checks selected by `device_cleanup`, `gateway_history`,
`profile_editor_save` and `cleanup_checkpoint` passed. The native gateway
fixture simulated a gateway returning between preview and approval and verified
that the removal was refused. Physical gateway reconnection was outside this VM run.

### Desktop review of companion cleanup

The [managed-run regression](../../src-tauri/src/mcp/server/device_history_tests.rs)
paired a disposable companion and disconnected it. Before the fix a Yolo
request removed both a remembered controller and the paired installation
without asking. The same test passed after the fix. Its mixed request
waited before either removal, exact replay kept the pending proposal and a
changed selection conflicted. Declining the proposal preserved both records.
A late approval did nothing. From the same preview, an ordinary history-only
request succeeded under Yolo. A companion-only request waited for a separate
desktop decision and replayed the approved receipt.

The [policy checks](../../src-tauri/src/mcp_tools/effect_tests.rs) also cover
the desktop requirement for erasing a paired USB companion's saved setup
credentials. This is a shared software policy test. It sends no USB command.

### Desktop review of panel access

The initial SDK comparison declined a direct assignment, then submitted
the same installation through `companion_publish_commit`. The latter
changed membership without a review. After the fix, the
[SDK and WebKit comparison](../../tests/ui/native/publication-access.mjs)
in `controller-reassign` paired a disposable native client over WSS. Both
paths waited for approval. Declining preserved the host snapshot. Approving
the new request granted access. Explicitly retaining that installation and
omitting the list both saved the panel directly. An empty list then required
approval to remove access. Each committed receipt matched native inventory
and replayed without a second change.

The [managed Assistant regression](../../src-tauri/src/mcp/server/companion_assignment_approval_tests.rs)
now verifies that Yolo waits for desktop review before replacing an existing
panel or removing the assignment. Changing the selection under the same
operation ID conflicts. Declining a proposal, aborting its upload and
renaming the installation before approval all preserve the prior assignment.
The approved operation returns the saved panel and replays its receipt.

A separate two-test VM run checked `companion_unassign` directly. Before
the fix, the managed Yolo request immediately removed a saved panel from
a paired installation and both checks failed. After the fix, both passed.
The assignment remained intact while the decision was pending and after
refusal, including a late approval attempt. A fresh approved request
removed only the assignment. Both paired clients remained registered and
replay returned the same receipt without another host revision. Auto still
classifies the removal as destructive.

The final instrumented native run passed all 285 checks selected by
`mcp::` and `mcp_tools::`. LLVM measured 99.60% line coverage in
`approval_dialog.rs` and 73.64% in `approval_execution.rs` from the same
test executable and fresh profiles. The
[dialog tests](../../src-tauri/src/mcp/server/approval_review_tests.rs)
confirmed the access review shows every listed change, including the last
installation, and presents distinct approval and refusal buttons. The
[dispatch tests](../../src-tauri/src/mcp_tools/tests/approval_execution.rs)
rejected retired credentials after reauthorization, including a request to
open a driver utility. They also rejected stale game library revisions.
The desktop decision test seeded a dirty draft proposal, approved it with
no editor mounted and replayed the refusal to discard it. The integration
callback received the reviewed identity, revision and original deadline.

The [service tests](../../crates/companion-service/src/host_content/tests.rs)
also exercised changed publication bytes, unchanged membership on a new
panel revision, assignment removal and a lost authorization inside the
SQLite writer. Reopening the database confirmed the old assignment survived
the refused write. A [live session test](../../crates/companion-service/src/compiled_hub_tests.rs)
opened a session after review while retaining the same host token. The stale
decision left the session connected. A new review allowed removal.

In the private VM keyring session the instrumented companion service passed
all 286 library tests, including the normally ignored native key persistence
test. LLVM measured 94.45% line coverage across the service source tree,
98.73% in `host_content/selection_approval.rs`, 100% in
`host_content/selection.rs` and 92.13% in `hub.rs`.

The [publication transfer regression](../../src-tauri/src/mcp_tools/companion_controls/tests.rs)
also submitted a valid compiled publication padded with JSON whitespace
to exactly 13,631,488 bytes. The native MCP tools and gateway committed
all 1,664 chunks in 49.355 seconds. The full-size check used native calls.
The WebKit and HTTP SDK comparison used the smaller flight fixture.

```sh
OSG_MCP_FULL_PUBLICATION=1 cargo test --locked --manifest-path src-tauri/Cargo.toml \
  --lib publication_exceeding_the_regular_operation_limit_commits_once -- --nocapture
```

## Focused regression checks

```sh
dbus-run-session -- bash -ec '
  printf %s ephemeral-ci-keyring | gnome-keyring-daemon --unlock --components=secrets
  cargo test --locked --manifest-path crates/companion-service/Cargo.toml --lib -- \
    --include-ignored --test-threads=3
  cargo test --locked --manifest-path src-tauri/Cargo.toml --lib -- \
    mcp:: mcp_tools:: idle_update_cancellation_never_initializes_companion_services \
    active_backup_cancel_through_tools_fences_commit_and_retains_exact_replays --test-threads=2
'
pnpm mcp:test
node scripts/mcp-parity/check.mjs
node --experimental-test-coverage --test-coverage-include='scripts/mcp-parity/*.mjs' \
  --test-coverage-lines=71 --test-coverage-branches=71 --test-coverage-functions=71 \
  --test scripts/mcp-parity/check.test.mjs
```

The initial focused native run passed 275 tests. The 38 JavaScript MCP tests
passed. After the filter updates, all 12 parity checks passed. The guard
checked 78 workflows, 1,318 baseline action anchors and 46 behavioral
contracts. Its scripts measured 98.94% line, 82.84% branch and 90.48%
function coverage. This guard checks registrations and references.

The second Linux VM also ran 20 filter, activity and component guide tests
and 146 profile and system inventory checks. All passed. These checks cover
the production components alongside the SDK scenarios.

```sh
node --test src/lib/filters/filter-panel.test.mjs src/lib/games/filters.test.mjs \
  src/lib/activity/model.test.mjs src/lib/style-guide.test.mjs
node --test --test-concurrency=2 src/lib/{profile-editor,profile-editor-open,profile-editor-snapshot,profile-virtual-layout-editor-ui,profile-graph,profile-processing,profile-signal-lanes-ui,profile-control-connections,profile-desktop,system-inventory}.test.mjs
```

The direct assignment contract also links the [mobile panel test](../../tests/ui/mobile-compiled-panel.mjs).
MCP may request host assignment or disconnection. The companion controls local
Start, widget input and failure handling. The SDK cannot synthesize widget input
or start the mobile session.

## Qualification limits

This run covers the Linux development app. It does not establish signed-in
Claude or Codex operation, process isolation for third-party adapters,
packaged startup, Windows output or elevation, or physical USB behavior.
The VM had no udev port notifications. The idle cancellation check did not
flash firmware or open the host's credential store. The restore scenario
stopped at the restart boundary.

## Additional VM checks for issues 172 through 176

These follow-up runs used the same Linux development app and disposable fixtures.
They are separate from the nine scenarios above. A temporary Node loader selected
the WebKit page adapter and Linux fixture executable for the Windows-oriented tests.
The notification check resized the isolated Xvfb window through X11. These
adaptations were confined to the VM test run.

- [New conversation](../../tests/ui/mcp-assistant-new-conversation-native.mjs)
  retired a live read-only turn. The old synthetic adapter acknowledged cancellation
  and sent late text. The new transcript excluded it and the replacement adapter
  received zero history turns. The old process and workspace disappeared within
  639 ms in the first run and 320 ms in the second.
- The second run also exercised [assistant notifications](../../tests/ui/mcp-assistant-notifications.mjs)
  during the live turn. Two messages left the draft, Stop, drawer toggle and
  dismiss controls reachable without overlap at 800 × 600 and 480 × 560.
- [Profile selection and reset](../../tests/ui/mcp-profile-select-native.mjs)
  preserved the applied owner and checked write scope and exact replay.
  Reset rejected a declined request and a stale review, then restored the
  disposable library to one profile after approval.
- [Desktop readiness and recording](../../tests/ui/mcp-desktop-status-native.mjs)
  agreed across native commands, the SDK and the portal. The original fixture
  waited for an enabled Windows control. The Linux variant verified an
  unqualified desktop, a disabled switch and no native submission, then stopped
  before the Windows-only enablement step.
- Desktop settings approval and all five synthetic adapters passed again.
  The [audit checks](../../tests/ui/mcp-approval-audit-native.mjs) verified
  ordered events, the operation, proposal and target identities and exclusion
  of sensitive fixture values.

## Native settings and designer follow-up

```sh
python3 scripts/mcp-parity/linux-approvals.py settings-observation designer-compiler
OSG_MCP_SETTINGS_OBSERVATION_BROWSER_URL=http://127.0.0.1:1420/ node --test tests/ui/mcp-settings-observation-native.mjs
```

The browser invocation needs a running development server and Playwright.
The VM selected its system Chromium through a local Playwright launch wrapper.

The [AI settings subscription check](../../tests/ui/mcp-settings-observation-native.mjs)
originally used a Chromium breakpoint unavailable on WebKitGTK. Attempts to
connect to the Windows Sandbox development WebView also failed because it
exposed no debugging endpoint. On WebKit the test now observes the actual
Tauri IPC fetches. It counts opens, closes and status reads without storing
credentials. The opening subscription produced no idle reads over 5.5 seconds,
an external edit appeared without a token, hiding the page closed the subscription,
and explicit Refresh made one read. Chromium passed the separate browser-only
case with disabled settings and no native requests.

The [designer compiler check](../../tests/ui/mcp-designer-compiler-native.mjs)
timed out while sending a single inspector expression of 2,250,378 characters.
Transferring the draft to the WebView in smaller pieces preserved one native
workspace write. The SDK test compared bounded text, compiled widgets and panels,
artifact hashes, mounted edits, Try, discard, ownership, stale actions, replay
and saved revisions. This evidence covers the Linux development WebView.
