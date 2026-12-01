# Companion, settings and planned AI contract details

These are proposed contracts, not tools already implemented. Current evidence comes from committed cockpit HEAD. They complement the shared execution contract; use its common result envelope, authenticated principal, operation identity, admission, observation and cancellation rules. All request objects reject unknown fields recursively. Bounds below are proposed acceptance limits, not claims about current implementation.

## Current authoring semantics and corrections

- `src/lib/CompiledCompanionDesigner.svelte:157-165` opens a saved panel by cloning it into local `draft`; New makes a local draft and sets `dirty`. `change`, undo and redo alter that clone. These edits are absent from `designer_workspace_read` until explicitly saved. Local widget edits likewise live inside `GenericWidgetDesigner.svelte` source history. Existing workspace tools read/write committed authoring data, not an open editor's unsaved buffer.
- The ordinary panel UI Save requires a current compiled result (`saveDisabledReason`, line 41). Save captures the panel, commits workspace/source/publication, then calls `synchronizePanel` in `src/lib/panel-actions.ts` to publish/select. These are sequential operations: a later publication/selection failure can leave authoring data committed. Do not call this a single transaction spanning workspace and host assignment.
- `importPanel` persists the imported source draft without its publication, then opens it dirty with “Compile this panel.” Native workspace validation permits 0 widgets, and a panel without a saved publication. Thus MCP can create/edit/delete a **saved panel draft** via full workspace commit without compiling or assigning. That is stronger than the ordinary UI Save affordance, but does not provide unsaved-editor introspection, compile or Try.
- `widget_save` is an upsert: `src-tauri/src/companion/storage/widgets.rs:37-53` replaces an existing source ID or appends a new source. A dedicated `widget_create` task is unnecessary for persisted creation. Native workspace write also merges submitted sources with the existing library (`workspace.rs:170-172`), then writes the union into the workspace. **Omitting a source does not delete it.** There is no library-source Delete button in the current `CompiledCompanionDesigner.svelte` Widgets list and no native/MCP delete operation. Removing a placement or scene layer is a different supported operation. Widget deletion is a future product capability, not an existing manual/MCP parity defect.
- Native workspace admission allows 256 sources / 8 MiB library, 20 panel drafts, 1–16 pages/draft, 0–192 placements/draft, and at most 100 archived publication revisions (`workspace_validation.rs`). Current frontend workspace validation is stricter: one compiled presentation per panel and 20 overall (`compiled-companion-library.ts`). A native-accepted workspace can therefore exceed frontend reopen limits. Proposed shared authoring contracts must use one authoritative bound or reject such snapshots before commit; do not label upload success alone as successful UI parity.

The existing chunked upload has workspace and library revision fences, a content digest, exact offsets,
bounded bytes and an atomic database commit. Reuse it for persisted authoring. The editor-session
operations below cover the unsaved panel or widget in the mounted editor.

The desktop exposes `designer_editor_open`, `designer_editor_status`, `designer_editor_attach`,
`designer_editor_inspect`, `designer_editor_edit`, `designer_editor_discard` and `designer_editor_release`. Status reads the visible editor's ID,
revision and edit flags. Attachment requires an exact ID and revision and a write credential.
The owner's inspection reads JSON in 32 KiB base64-encoded chunks, with an exact revision for
later offsets. The attachment expires after two minutes idle and is retired when its credential
is revoked or the main window reloads. Release leaves the mounted draft as it was.

Open takes an operation UUID, the editor kind, a blank source or saved ID, and the exact
workspace and library revisions from `designer_workspace_read`. Replacing a visible
clean editor also requires its exact ID and revision from `designer_editor_status`.
The desktop loads and validates the saved base and rechecks both revisions at confirmation. Dirty or busy
editors and other clients' attachments are protected. Success returns a new editor ID,
an owned session, and the saved base revisions. The workspace stays unchanged.

Edit takes the session UUID, exact editor revision, operation UUID, and a replacement, undo, or
redo action. A replacement keeps the current draft ID and passes the panel or widget editor's
validator. Large replacements use `designer_editor_upload_begin` and
`designer_editor_upload_chunk` to stage up to 8 MiB of UTF-8 JSON with a verified SHA-256 digest.
Edit returns the resulting revision and history flags. The UI shows the result in its existing
history, and the saved workspace changes only through Save. A rejected edit leaves the draft
and edit history intact.

The local Cockpit window claims each authorized edit once. Release cancels an unclaimed edit.
If an admitted edit is still pending, release returns busy. Inspect the result and retry release
with a new operation UUID. If delivery cannot be confirmed, inspect the draft before issuing
another edit.

Discard takes the owned session UUID, exact editor revision, and operation UUID. A clean
draft closes directly. A dirty draft opens the native Cockpit review for that exact
revision. Edits made during the review, including panel assignment changes, cause the approval to go stale.
Discard is blocked while a focused field has pending input. A successful
discard closes the draft and retires the session. The response includes the observed
saved workspace and library revisions. Discard performs no saved workspace or assignment writes.

Prepare Save takes an operation UUID, the owned session UUID, and the exact editor, workspace
and library revisions. It compiles the mounted draft and returns `expectedBuild` with the
artifact hash and Browser target. A panel build also includes the observed companion host token.
Save takes a fresh operation UUID, the same revisions, and that build. Cockpit verifies the
mounted draft and stores the workspace and widget library in one SQLite commit. A saved widget
closes. A saved panel stays open.

Panel Save reports companion selection as `committed`, `failed`, or `uncertain` separately from
the saved workspace revisions. The host checks the original token when committing selection.
If updating an active profile fails after selection commits, the receipt includes the application
error. Replay the same operation UUID to recover the result and read the committed workspace
before retrying a failed or uncertain selection.

Open an unsaved widget in the mounted UI, edit it through the attached session and confirm that
the library read still returns the saved source. Reject a stale concurrent edit. Discard and verify
that the stored revision is unchanged. Repeat with Save and compare the returned revision with the
workspace observation. A second client must be unable to read or discard the first client's private draft.

## Compile and local Try

The compiler tools are implemented for the desktop Browser target. Compile start and cancel
require write scope for their caller-owned job state. They send no device commands and leave the
saved workspace alone. Read status or artifacts using the same authenticated caller.
Designer inputs above the normal MCP request body limit can use an upload of up to 8 MiB.
Call `designer_compile_upload_begin({operationId,byteLength,expectedHash})` with a SHA-256 of
the exact UTF-8 input JSON and `designer_compile_upload_chunk({uploadId,offset,base64})`
with up to 48 KiB decoded per chunk and at most 1,024 chunks. Then pass `input:{kind:"uploaded",uploadId}` to compile
start. An exact repeated chunk returns the retained offset.

Try uses a successful artifact's immutable behavior definitions. A step advances the local clock,
then applies its ordered list of inputs, synthetic feedback and page changes. Inputs name a
declared behavior event and optionally supply its allowed signal updates. Panel inputs identify
a widget on the active page. Feedback names a panel channel or a widget feedback signal.
The step reports only local requested outputs. Synthetic feedback provenance stays inside the
simulator. If any event fails admission, the sequence, clock and state from before the step remain.
Large replies flag details dropped to fit the exact operation replay budget. Requested outputs
take priority over region details and trace entries.

Common types: `Id` is 1–64 printable ASCII characters matching current designer IDs; `Hash` is `sha256:` plus 64 lowercase hex characters; `Revision` is a safe nonnegative integer; `Scalar` is boolean, finite number or UTF-8 string at most 120 characters. Compile admission reuses current source, draft, capability and asset validators. No filesystem paths, executable code strings, arbitrary worker URLs or device target IDs are accepted.

| Task | Strict input | Success data | Boundaries and negative outcomes |
| --- | --- | --- | --- |
| `designer_compile_start` | `{operationId, input: {kind:"widget", source:WidgetSource, parameters:Record<Id,Scalar>, width:int[1,8192], height:int[1,8192]} \| {kind:"panel", draft:CompiledDraft, sources:WidgetSource[0..256]}, target:{kind:"browser", motion:boolean, audio:boolean}}`; serialized authoring input <=8 MiB; panel retains 192 placements/16 pages | `{compileId:UUID,inputHash:Hash,targetHash:Hash,state:"queued"}` | Pure compile job owned by caller; no workspace save, publication, assignment or output authority. Exact typed union; reject unsupported target, invalid source/binding, stale referenced content, excessive resource estimate, exhausted capacity. ESP32 is not silently substituted. |
| `designer_compile_status` | `{compileId:UUID}` | `{state:"queued"\|"running"\|"completed"\|"failed"\|"cancelled", completed:int,total:int, diagnostics:Diagnostic[0..256], result?:{artifactId:UUID,artifactHash:Hash,byteLength:int,resources:ResourceSummary,fallbacks:Fallback[0..64]}}` | IDs scoped to requesting principal; unknown/expired/wrong owner rejects. Diagnostics carry source/node/property path, severity and bounded message; cap reply at 256 KiB and report truncation explicitly. |
| `designer_compiled_read` | `{artifactId:UUID,expectedHash:Hash,offset:int>=0}` | `{hash,byteLength,offset,base64,nextOffset:int\|null}`; <=48 KiB decoded chunk | Immutable artifact bytes; reject wrong hash, offset beyond length, expired/wrong-owner artifact. Reading never publishes. |
| `designer_compile_cancel` | `{operationId,compileId:UUID}` | `{state:"cancelled"\|"already-terminal",terminalState?:string}` | Cancels exact job only; completed artifact remains immutable. No new result may be published from a worker after its cancellation generation. |
| `designer_try_begin` | `{operationId,artifactId:UUID,expectedHash:Hash,pageId?:Id}` | `{tryId:UUID,state:"ready",sequence:0}` | Fresh simulator state; never host assignment, native input, device dispatch or game feedback subscription. Artifact must be successful/current and compatible with browser simulation. |
| `designer_try_step` | `{operationId,tryId:UUID,expectedSequence:int>=0,events:TryEvent[1..64],advanceMs:int[0,1000]}`; `TryEvent` is declared input event with typed values, declared feedback injection with quality/provenance, or local page selection | `{sequence,requestedOutputs:Output[0..256],regions:RegionState[0..128],trace:Trace[0..256],traceTruncated:boolean}` | Deterministic bounded simulator clock/work; reject unknown event/signal/page, wrong type/range, contradictory feedback quality, stale sequence and >10,000 ms cumulative run. Requested intent is never described as game-confirmed output. |
| `designer_try_end` | `{operationId,tryId:UUID}` | `{state:"ended"\|"already-ended"}` | Reset gesture/output/simulation state. Wrong owner rejects. End on expiry/cancel/server stop. |

Capacity is 2 concurrent compile jobs per caller, 8 globally, 32 MiB aggregate retained compile artifacts and a 10-minute job and artifact lifetime. Try allows 2 active sessions per caller and 8 globally. A Try session expires after 2 minutes idle and is retired when its credential is withdrawn or Cockpit stops. Source edits reset the mounted editor's Try state and invalidate its local compilation. MCP sessions retain their own exact compiled input.

## OS autostart

The UI calls native `set_autostart` from `DesktopPreferences.svelte` with the fingerprint from `settings.autostart`. Cockpit publishes an updated fingerprint for file or registry edits even when the effective enabled state stays the same.

- `desktop_autostart_get({}) -> {supported:boolean,enabled:boolean|null,registrationHash:Hash|null,error:{code,message}|null}` reads OS registration and the known executable identity.
- `desktop_autostart_set({operationId,enabled:boolean,expectedRegistrationHash:Hash}) -> {supported:true,enabled:boolean,registrationHash:Hash}` requires write scope. Cockpit serializes its own writes, checks the fingerprint just before applying the change, and verifies both the effective state and registration presence afterward. The native service chooses the executable, registration location and contents. An exact operation replay returns the original outcome.
- A stale fingerprint returns `registration_conflict`. `unsupported_platform` and `registration_unavailable` describe preflight failures. A denied OS write with confirmed unchanged state returns `permission_denied`. If the result cannot be confirmed, `reconciliation_required` asks the client to read the current registration before trying again. Disabling affects future sign-ins and leaves the running app open.

## Assistant provider settings

Use `assistant_provider_get` and `assistant_provider_select` for the desktop provider selection. Supported values are `off`, `acpClaude`, `acpCodex`, `acpGemini`, `acpOpenCode`, and `acpPi`. Desktop settings list all supported ACP agents and disable options whose adapters Cockpit cannot detect. An external Codex client operates Cockpit through native MCP tools and manages its own conversation.

Use the revisions from `assistant_provider_get` with `assistant_models_get` to discover the selected adapter's models. `assistant_models_save` accepts `chatModel` and `autoModel` separately and stores them for that adapter. Set either field to `null` to restore its default. Pi stays on the adapter default because switching can change the adapter's own configuration.

## Availability, not absence

- Mobile: `crates/companion-service/src/client.rs:795-822` derives authentication availability from protected-store status and the native platform. Android/iOS auth is refused unless both debug assertions and feature `mobile-qualification` are enabled. The reason explicitly names native protected-store and lifecycle qualification (#55/#56); local preview and protected-store probing remain available. Locked/missing store and saved credential open failures are separate native errors. Local Network denial also has a separate `check_network_access` error. Host `companion_pair_offer(kind:"mobile")` existing does not prove iOS authentication works or a physical phone is qualified.
- ESP32: `src-tauri/src/companion/host/commands.rs:21-30` explicitly pauses new pairing while its replacement renderer is deferred. It refuses an ESP32 offer and provisioning without a nonempty paired companionId, with “ESP32 pairing is temporarily unavailable.” Existing paired screens retain their connection-settings flow. Approved firmware update, candidate validation and physical USB absence are separate states, not evidence that MCP tasks are missing.
- Generic compiled designer: `CompiledCompanionDesigner.svelte` labels Browser target and disables assignment choices whose client kind is not browser. `companion/storage/widgets.rs` guide explicitly says ESP32 remains outside this feature. Having firmware/USB tools does not add compiled ESP32 support. Record unsupported target/gate separately from absent compile or simulation API.

Current behavioral references: `tests/ui/generic-widget-designer-native.mjs`, `mcp-widgets-native.mjs`, `mcp-designer-observation.mjs`, `sqlite-designer-native.mjs`, `desktop-autostart-observation-native.mjs`, `companion-firmware-update-browser.mjs`, and native `companion/storage/workspace_tests.rs`, `widget_tests.rs`, `companion/host/tests/upload_validation.rs`, plus client authentication tests in `crates/companion-service/src/client.rs`. These are source references; this audit did not execute or claim physical qualification.
