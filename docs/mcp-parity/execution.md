# Shared execution, provider and event contracts

These interfaces are implementation requirements for [execution and approval](https://github.com/opensimgear/cockpit/issues/172),
[typed adapters](https://github.com/opensimgear/cockpit/issues/173) and
[providers](https://github.com/opensimgear/cockpit/issues/174). Existing external MCP callers continue to
discover the running server's catalogue and use its operation ledger. The interfaces below describe the
additional native policy boundary required by those milestones.

## Admission and execution

UI, external MCP and provider tool calls resolve the same registered workflow and typed arguments.
The native dispatcher supplies identity, access scope and generations from its authenticated context.
It resolves the authoritative command from the catalogue. The caller cannot supply a manager, command
string, approval decision or native authority. Direct adapters such as listener administration and
credential replacement enter the same policy boundary as gateway-backed mutations.

| Interface | Input and result |
| --- | --- |
| Discover | Domain and bounded page → tool names, exact JSON schemas, effects, native availability and reason. Filter by credential and platform. The UI can render the same reason returned by MCP. |
| Inspect / prepare | Validated typed arguments and current snapshot → bounded data, or an immutable proposal containing canonical tool and arguments, effect, target, expected revisions, route/owner, issuer, run/provider generation and expiry. Read-only compilation can produce a draft handle scoped to the requester. |
| Submit | Tool, schema-checked arguments and operation UUID → completed readback, native rejection, pending job, or awaiting-approval proposal ID. A retry with the same identity and payload joins the same operation. An altered payload conflicts. |
| Decide | Trusted desktop UI receives a native-rendered summary of target, effect and current state. A human allow/deny decision is bound to the exact proposal. Consume an allow decision once, rechecking every guard under the owner's commit admission. Denial, expiry or stale state ends the proposal. |
| Observe / reconcile | Operation ID → state, bounded progress, cancelability and native result/reference. After a disconnect query the original operation and authoritative target. An unknown outcome remains uncertain until readback resolves it. |
| Cancel / stop | Exact job/run/owner identity → cancellation requested or terminal state. Keep capacity for urgent stop independent of approval and tool queues. Once a native commit passes its cancellation boundary, finish reconciliation and report its actual outcome. |

Classify each concrete request by its most consequential effect. Inspecting device input is a read.
Saving a portable draft is routine configuration. Applying it can drive live output. Saving an automatic
rule can grant future activation. Installer/file writes and OS registration use native preflight and
elevation. Deletion, reset, restore, destructive replacement and changes to access require trusted human
confirmation in automated execution. An operation that changes credentials also rechecks its listener
generation and scope at commit. Pairing decisions, consent and elevation use their native human surfaces.
An external caller can initiate a request, observe its state and cancel while pending.
Cockpit displays the current proposal in the trusted main window. Cancellation,
requester retirement and expiry release that review and close it in the window.
A desktop decision names the exact pending proposal. The operating system still
owns any separate elevation or consent.

Disablement, revocation, provider switch, sign-out, shutdown and restore invalidate queued proposals for
the retired generation. Restart does not restore approval authority. Already executed changes retain
their real native outcome. Readback uses saved revision, runtime owner, device acknowledgement or
installer result as appropriate. Audit only operation IDs, workflow, safe target metadata, decisions
and terminal outcome. Omit prompt bodies, credential material, pairing payloads and uploaded bytes.

If an admitted native worker unwinds before producing a result, the ledger
retains `uncertain` under the original operation ID and any proposal ID.
Replaying the request returns `outcome_uncertain` without running the write
again. Inspect the authoritative native target before another write. An HTTP
timeout can leave the original worker running. Poll `operation_status` with
the same ID for its eventual result. The current ledger survives reconnects
within the running Cockpit process.

The ledger reserves 16 urgent operation receipts per requester for up to 64
external clients and the active assistant run. Ordinary operations use their
own 128 receipts per requester and 16 external client slots. Both quotas use
the same operation identity for replay and `operation_status`. An urgent Stop
can reserve its receipt even when the ordinary ledger is full.

For protected operations, Cockpit also keeps a bounded approval journal in
the local security database. It records operation and proposal IDs, the
requesting credential identity, an argument digest, and lifecycle states.
Restart retires pending approvals as `stale` and recovers interrupted
execution as `uncertain`. A recorded terminal outcome returns a summary;
read the native target for current details. The journal stores no approval
authority, payload or native result body, and restore excludes it. Cockpit
keeps up to 4,096 credential entries and a separate pool of 512 assistant entries.
When the assistant pool fills, a new approval replaces the oldest record from
another assistant run. On startup, Cockpit reclaims records for retired credentials
and assistant runs.

The native assistant host can read an operation receipt by its run handle and
operation ID after Stop. A pending approval becomes cancelled on Stop and stale
when a replacement run retires it. An already executing operation keeps its
actual outcome when the worker reports back. The in-memory history retains
receipt IDs and phases for the last 32 retired runs with recorded operations.
The host can use those receipts to decide which native state to read back.

The retained operation is `completed` when the tool returns a successful
receipt. A generic execution error is `failed` and keeps the original error
under `result`. Read the native target to determine any effects of a failed
write. An unavailable prepared draft is `expired`. Domain jobs such as
profile activation still report their own lifecycle through their job tools.

### Effect discovery

Registered tools publish their native policy at `_meta["opensimgear.org/effect"]`.
The `default` class applies unless an ordered `overrides` entry matches. Each
entry supplies a field `path`, an exact `equals` value and the resulting
`effect`. For example, a gateway configuration reset is `destructive`,
while applying a configuration is `live-device`.

The dispatcher evaluates the policy against typed arguments before dispatch.
Write scope is independent of the effect classification. A tool can require
write scope to inspect hardware or export a certificate. The policy describes
effects and cannot grant approval. Human proposals and decision enforcement
are still required before the shared approval contract is complete.

### External profile deletion

An authenticated `profile_delete` request with a current profile revision
returns `awaiting-approval` and a proposal ID. The native desktop prompt
shows the exact profile, revision and requesting credential identity.
Only its explicit Delete choice starts execution. The native commit path
rechecks the original credential epoch, active owner, saved revision and
two-minute deadline. MCP callers can poll with `operation_status` or cancel
their own pending request with `operation_cancel`, both using the original
operation ID. Identical retries share the retained outcome.

The server displays one dialog at a time. Cancellation or expiry invalidates
the pending request immediately at admission. A native dialog can remain on
screen until a person dismisses it, and its callback cannot revive the request.

### External retained output acknowledgement

Use `profile_retired_recovery_status` to read the exact uncertain output
reference. `profile_retired_recovery_acknowledge` binds its journal identity,
owner generation and full record hash to a desktop approval proposal.
Cockpit rechecks the exact record and the requesting authority before
committing the acknowledgement. It sends no device output. Poll or cancel
with the original operation ID. A cancelled or stale proposal preserves
the recovery record.

### External backup removal and restore

The same proposal lifecycle protects `storage_remove` and `storage_restore`.
The desktop prompt identifies the saved backup and inventory revision. An
approved restore also describes when saved data and credential authority will
change. MCP restore arguments contain the backup ID and exact revision and
cannot supply a confirmation flag. Native execution supplies confirmation
only after the desktop approves the exact proposal.

The commit path rechecks the captured database incarnation, backup inventory
revision, requester epoch and decision deadline. Restore still requires
stopped profiles and cleared recovery and queues replacement for the next
restart. Whether restore starts from desktop backup controls or an approved
MCP request, stopping the runtime retires the assistant run and makes pending
approvals stale. MCP settings and credentials reject writes at this boundary.
Storage status, existing operation receipts, and an exact restart approval
remain available until Cockpit restarts.

Activity records each proposal, desktop decision, cancellation and terminal
outcome with the workflow, operation ID, proposal ID, target ID and revision.
Those records omit credential details, tool arguments and native result bodies.
The restore outcome records when Cockpit queues replacement for restart.

An MCP `storage_restart` request opens a desktop approval for the exact queued
backup and restore revision. Poll or cancel using the original operation ID.
Cockpit rechecks the requester and queued restore before scheduling a single
restart. A scheduling receipt confirms the restart request. Verify restore
completion in the reopened desktop and issue fresh MCP credentials.

### External game removal

Use `games_list` to get the game ID and `libraryRevision`, then pass that
revision as `expectedRevision` to `game_remove`. The native prompt identifies
the game and library revision. If the library changes before the approved
commit, the proposal becomes stale. Approval removes the registration and
its saved installations from Cockpit. The installed files stay on disk.

External `game_discovery_apply` also requires approval when its native plan
removes or replaces a saved installation. The approval covers the complete
batch, the exact scan and saved library revision. A changed scan, library or
effective plan makes the proposal stale. The prompt shows the total and up to
four affected installations from the MCP plan. Add-only batches apply directly.

External `game_tag_definitions_save` requests desktop approval when the proposed
taxonomy removes existing tag IDs. The prompt shows how many tags and saved
assignments would be removed. Changing the saved library after the proposal makes
it stale, including assignment changes that leave the taxonomy itself unchanged.
Adding or renaming tags applies directly.

`game_integration_remove` requires desktop approval for the selected
installation and exact saved provider setup. DCS approval also binds the
resolved Saved Games folder and the Cockpit-managed recovery receipts.
For an API-based provider, the receipt confirms the settings write.
For DCS, the receipt is `queued` and includes the native job ID.
Inspect `games.jobs` for the file-removal outcome.

### External Activity clear

`activity_clear` returns a pending proposal for the retained Activity history.
The desktop prompt shows the number of events included and the last included
event ID. The approved native transaction removes only events up to that ID.
Events collected while the prompt is open, including its own approval audit,
remain available. Cancelling preserves the original history.

`activity_settings_save` requires desktop approval when the request shortens
retention. The prompt shows the current and proposed periods. Commit checks
the captured retention revision before atomically changing the setting and
pruning expired history. An intervening edit makes the proposal stale, even
when the retention period returns to its previous value. Leaving retention
the same or increasing it uses the routine native path.

### External MCP listener changes and credential revocation

`mcp_settings_update` and `mcp_credential_revoke` require desktop approval
for the exact settings revision. The prompt shows the proposed listener state
and port or the credential that would lose access. Native commit rechecks the
requester's credential, listener generation, revision and deadline. After an
approved port change, reconnect at the approved port with a current credential
to inspect the original operation.

`mcp_credential_create` and `mcp_credential_rotate` use the same approval
and commit checks. MCP receives metadata and a desktop delivery receipt.
In **Settings → AI integration**, **Show token** reveals the approved
token once using the same display and copy controls as a manually issued token.
Cockpit can hold one approved token awaiting display. Revoking or replacing its
credential, or closing Cockpit, clears the pending token.

### External companion pairing

An MCP `companion_pair_offer` leaves the responding installation pending.
Use `companion_inventory` to inspect the request and send its exact
`requestId` and `companionId` to `companion_approve`. The trusted desktop
prompt identifies the installation and says when approval will replace an
existing credential. Cockpit checks the pending request, host revision,
expiry and requester authority at credential commit.

Use the original `operationId` to poll or cancel the MCP approval. Cancelling
preserves the unpaired request until the pairing flow itself is cancelled or
expires. Credentials are delivered through the native companion handshake.

### External companion revocation

Use the exact `companionId` and `snapshotToken` from
`companion_inventory` to request `companion_revoke`. The desktop prompt
identifies the saved installation and the number of assignments to remove.
Approval binds the credential, assignments and affected sessions. A changed
host snapshot or affected session makes the proposal stale.

Poll or cancel with the original `operationId`. Cockpit rechecks requester
authority at credential commit, then disarms and disconnects the affected
sessions. Denial or staleness causes no disarm or disconnect. A committed
revocation can report a cleanup diagnostic in its receipt.

### External companion listener changes

Use the exact `settingsRevision` from `companion_listener_get` as
`expectedSettingsRevision` when submitting `companion_listener_save`.
The desktop prompt identifies the binding, advertised host and discovery
settings under review. Poll or cancel with the original operation ID.
Approval rechecks the original requester and settings revision when the
configuration commits, then applies the accepted start or stop. A failed bind
leaves the approved configuration saved and reports the live listener error.

### External direct companion assignment changes

`companion_assign`, `companion_unassign` and `companion_takeover` request
desktop approval using the exact host `snapshotToken` from
`companion_inventory`. The proposal pins the controller instance, affected
sessions, publication and paired installations. Poll or cancel with the
original operation ID.

The approved change commits before Cockpit retires the affected sessions.
The receipt includes any cleanup diagnostic after a successful commit.
`companion_disconnect` remains available for stopping sessions.

### External companion publication pruning

`companion_prune` requests desktop approval for the exact removal set at
the observed host snapshot. The decision covers archived publications and
affected saved panel heads. Poll or cancel with the original operation ID.
Cockpit checks live assignments, sessions, and saved profile references at
commit. If the target or its protections change, request a fresh approval.
The `companionPrune` receipt reports how many publications were removed.

### External HID recording discard

`controller_hid_record_discard` requests desktop approval for the exact
sealed recording on the selected interface and capture generation. Use the
original operation ID to poll or cancel. Cockpit rechecks requester authority
and the sealed recording before discarding it. A replacement recording on
the same generation requires a new approval. Cancellation preserves the
recording for export.

### External USB configuration drafts

The `reset` and `discard` actions of `usb_module_config_change` request
desktop approval for the current device draft. Provide the observed USB route
and active profile owner. The USB worker checks the exact route, claim, active
configuration and draft before writing. Use the original operation ID to poll
or cancel. Reset loads build defaults into the draft. Apply and save are
separate native commands. If the module drops the reply, read the current
draft to reconcile the uncertain result.

### External CAN configuration drafts

The `reset` and `discard` actions of `gateway_config_change` request desktop
approval for a specific module on the selected CAN gateway. The native worker
checks the same route, setup claim, configuration revision and exact draft
before sending the guarded command. Use the original operation ID to poll or
cancel. Protected changes require firmware that supports configuration revision
guards. An uncertain reply calls for native readback of the draft and applied
settings.

### External companion firmware installation

`companion_usb_flash` requests desktop approval for a previously detected USB
device, a board profile and the exact native firmware release digest. A paired
update also binds the paired installation. The USB worker rechecks identity and
authority before it writes. If native USB enumeration cannot establish the same
device through boot mode, start the update from the desktop.

Poll or cancel the approval with the original operation ID. A successful
approval receipt contains the native `flashId` and means the worker started.
Use `companion_usb_status` to check installation progress and the final
result. `companion_usb_flash_cancel` can stop the worker during the boot wait.
If the worker reports an uncertain write, inspect the device before approving
another installation.

### External companion USB settings removal

`companion_usb_forget` requires desktop approval tied to the exact paired
installation and active USB link. The serial worker verifies the same
connection evidence before sending the command once. Cockpit confirms removal
from a correlated device response. A lost or ambiguous response yields an
uncertain outcome. Stop or recover any active profile that owns runtime state
before requesting the change. Use the original operation ID to poll or cancel.

### External game artwork reset

The `path:null` form of `game_background_save` requests desktop approval.
Supply the game ID and operation ID. The proposal binds the saved game library
revision. If saved state changes while the proposal is pending, submit a fresh
request. Use the original operation ID to poll or cancel. An approved reset
removes the saved override so Cockpit can use the default background.

### External desktop output permission

`local_settings_save` with `scope: "desktop"` requests desktop approval
before changing keyboard and mouse permission or scope. Use the settings
revision and active owner from `local_settings_get`. The native gateway
rechecks them and the admission generation before it can stop the existing
profile or save settings. Use the original operation ID to poll or cancel.
Keyboard and mouse output still requires a separate profile application.

### External USB companion provisioning

Send the exact paired `companionId`, proposed name and connection mode with
`companion_usb_provision`. For Wi-Fi, include the SSID and optionally request
reuse of the password already saved on that device for that SSID. Enter a new
password in the Cockpit review dialog. The MCP request and approval record carry
no password. The native worker rechecks the paired record and selected USB link
before it submits the setup. The one-time pairing offer can only replace the
reviewed companion credential while the requester remains authorized.

Use the original operation ID to poll or cancel approval. A submission receipt
means Cockpit sent the setup record. Check `companion_usb_status` to verify
the device completed setup.

### External companion pairing

`companion_pair_offer` starts a request for the selected companion type and
returns an ID in `pairingRequest.id`. In Cockpit, open Companions and
choose **Review pairing** to display the one-time link, QR code, or setup code.
The installation still requires a trusted desktop decision after it responds.

Use `companion_inventory` with the initiating credential to read the current
request and its exact responder. Use `companion_pair_cancel` with the receipt's
ID to cancel that offer and its undecided responder. Revocation of the
initiating credential retires its outstanding offer.

### External game process monitoring

`game_process_monitor_enable` requests Cockpit approval for the observed
X-Plane or Assetto process. The proposal binds the process identity and the
monitor's cancel generation. Once Cockpit accepts the request, Windows can
show a separate consent dialog. Check `games_list` for the native monitor
state after submission.

Use the original operation ID to poll or cancel pending Cockpit approval.
`game_process_monitor_cancel` also withdraws pending and active monitoring for
the game. A Windows consent dialog can stay open until the OS call returns.

## Provider boundary

| Interface | Inputs | Output and owner |
| --- | --- | --- |
| Configure / probe | Provider kind, validated endpoint or installed ACP identity, protected secret-store reference, timeout | Native provider settings return safe status and observed model/stream/tool capabilities. A failed probe preserves the previous selection. |
| Authenticate | Provider ID, expected settings generation, start/status/cancel/logout | Native auth manager owns browser consent, PKCE state, refresh and protected storage. Return expiring session ID, safe account status and reason. Late callbacks for retired sessions cannot select an account. |
| Start turn | Conversation ID, run UUID, provider generation, bounded history, user message and catalogue page | Provider adapter streams text and structured tool requests into a bounded native run. The adapter assembles and validates arguments before handing them to shared execution. |
| Resume tool result | Run UUID, provider generation, call ID, bounded structured result | Adapter delivers only the matched result. Provider text and tool output carry no authorization. ACP uses a managed restricted session. |
| Stop / retire | Run UUID and generation | Cancel inference and pending uncommitted calls. Report committed, pending or uncertain effects separately. Reject delayed provider fragments. |

Local Ollama and saved API-key connections use this boundary for assistant
turns. Managed ACP currently exercises a restricted development fixture.
A provider change requires a new generation. Public status exposes identifiers
and safe metadata from protected native storage.

### ChatGPT plan usage

The Cockpit repository reserves all rights in its [license](../../LICENSE).
OpenAI's Quickstart describes ChatGPT plan usage for open-source clients
and selected private clients. For the current Cockpit distribution,
qualification depends on an approved private client registration with plan
usage enabled. The repository has no record of that approval. See
[Sign in with ChatGPT Quickstart](https://developers.openai.com/siwc/quickstart)
and [Request a client ID](https://developers.openai.com/siwc/request-client-id).

Once qualified, the native adapter must own the browser consent, callback
validation, refresh and protected storage. Eligible inference uses the
streaming Responses API with function calls executed through Cockpit's local
dispatcher. See
[Models and inference](https://developers.openai.com/siwc/token-sharing-open-source/models-and-inference)
and [Preview limitations](https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations).

The development callback fixture binds the loopback listener before preparing
an authorization request. A random host ID is created once in the local
Cockpit configuration directory and reused after restart. Concurrent first
attempts use the same saved ID. An invalid existing ID stops authorization
so an existing account registration keeps its identity. The ID is outside
the SQLite snapshot used for managed backups. The fixture generates a fresh state, nonce, and
S256 verifier for each attempt, and checks the callback's host, path, state,
and optional client ID before consuming the code. Completion, cancellation,
and expiry close the listener. The native identity verifier uses RS256 and
checks the signing key, issuer, client audience, expiry, nonce, and selected
account subject. Native code exchange submits the original redirect and PKCE
verifier and checks the grant scopes from the token endpoint. The OpenAI token
and key URLs are fixed. Both requests are bounded and cancel together. The
development callback exercises the exchange with a local synthetic issuer and
never contacts the OpenAI endpoints. Validated sessions are sealed using the
native protection layer and stored per client and account outside managed
backups. Writes require the observed record revision. Development replay
exercises protected readback after restart and exposes only whether the fixture
account is stored. Native refresh holds the account lock through the request
and credential replacement. It preserves the saved grant when the issuer
omits scopes, fences an unconfirmed rotation, and clears definitively invalid
credentials while keeping the account mapping. The dev fixture completes two
successive rotations. Native sign-out clears credentials for the exact login
and keeps its account mapping. It sends the latest refresh token only to the
revocation endpoint and preserves the distinction between confirmed and
unconfirmed revocation. A stale sign-out cannot clear a newer login. Client
approval, live qualification, account switching, refresh scheduling, and
signed-in inference remain open under #174.

A provider adapter can list the native tool index by name prefix in pages of 12
and fetch the full schema for a selected tool by exact name. The schemas come
from the same catalogue used by the loopback MCP transport. Assistant runs
discover the schemas they can call. Provider configuration and management of
MCP-owned turns and conversations require the desktop or an authenticated
external MCP client. The adapter submits
each provider call ID once within a native run. Results carry that call ID, the
run UUID and provider generation. A run accepts up to 256 regular calls and
reserves 16 additional call IDs for urgent tools.
A retired run cannot deliver a late result.

The local Ollama preview is under **Settings → AI integration → Local assistant**.
Find models reads the names on the configured loopback port. Test model sends
one synthetic streaming function call and reports observed support. The test
can load the model and does not send Cockpit data or execute native tools.
MCP exposes the same checks through `assistant_ollama_models` and
`assistant_ollama_probe`. The latter requires write scope.

The connection starts disabled. Enable and save the exact port and model after
a successful test. A successful test is valid for 10 minutes within the current
Cockpit process. Saved settings are machine-local and use an exact SQLite revision.
Changing or disabling the saved connection retires the previous run. Read and save
the same settings from MCP with `assistant_ollama_settings_get` and
`assistant_ollama_settings_save`.

Ask uses the explicitly selected, enabled saved connection and sends one bounded turn to
`127.0.0.1` using Ollama's native chat endpoint. Both the connection test and the live turn
request and require Ollama's `application/x-ndjson` response type. The turn starts with
two profile reads and a discovery tool. Exact discovery advertises the canonical schema on the next request.
The bottom bar opens the assistant across Cockpit pages. Closing it preserves
drafts, conversation and any active turn for the current desktop session. The
adapter accepts up to 12 prior text pairs, with an 8 KiB limit per message and
a 64 KiB combined text limit. Historical messages carry no tool calls. New
conversation clears local context and retires its previous run.
The desktop shows the current round's response text and native tool progress
while a turn is active. Desktop and MCP progress identify finished mutations
by their owned native operation ID as soon as the receipt is available.
If the provider fails, the drawer retains the prompt,
partial text, and native operation receipts in the failed turn. A stopped
turn also retains the text already shown and its native receipts. Only
completed replies enter the next request's history. Stop retires the exact run, cancels
the in-flight HTTP exchange, and releases its capacity once the bounded
decoder exits. Retired responses cannot dispatch more tools.
To recover a mutation outcome, use the native operation ID with
`operation_status` or the retained run receipt.

Completed profile creates, renames, copies, imports, and prepared saves carry
the saved profile ID in the assistant's native receipt. The drawer can open
that exact profile through normal Cockpit navigation and its unsaved-draft
prompt. MCP-owned turns expose the same ID in `assistant_turn_status` for
`profile_get` or `profile_editor_begin` with the current saved revision.

The drawer displays the existing native review's title and effect summary for
its own pending operation. The trusted desktop dialog remains the decision
surface. A native approval signal refreshes the scoped receipt after a decision
or dismissal, so the drawer reflects the recorded outcome independently of
the assistant's response text.
Each retained request ID remains bound to one run, so a later turn cannot
replace its receipt ownership.

## Events and acceptance

Each event carries a run or operation ID, generation, monotonically increasing sequence, kind and
bounded typed payload. Kinds cover text delta, tool proposal, approval requested/decided, progress,
tool result, provider error and terminal outcome. Native state records the latest snapshot. On sequence
loss or reconnection the renderer reloads the snapshot before displaying later events. A closed chat
panel can reattach to the same run. New conversation retires the previous chat context explicitly.
Use the existing observation service for native state and the existing mutation ledger for effects.

The acceptance fixture submits identical guarded mutations from an external SDK client and an embedded
provider stub. Compare authoritative revisions, recovery behavior and readback. Exercise stale owner,
duplicate UUID with changed arguments, denial, expiry, a late provider callback after sign-out, and a
disconnect on either side of commit. Each rejected proposal leaves the target revision unchanged.
A committed write remains observable after chat cancellation. A restricted ACP tool request must pass
the same native admission. The renderer reports saved, running, pending, failed, cancelled and uncertain
outcomes separately.
