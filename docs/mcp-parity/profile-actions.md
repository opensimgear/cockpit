# Profile action registrations

The profile handlers are registered under the authoring and copy workflows in
`contracts.json`. The inventory records the current coverage of each workflow.

## Typed authoring behavior

`src-tauri/src/mcp_tools/authoring.rs` accepts a full typed document or its
strict `Edit` union through `profile_prepare_changes`. Inspect the compilation
with `compilation_inspect`, then persist with `profile_save_prepared`.
Preparation does not save or apply, and prepared save does not replace the
visible editor's working copy or apply its active run.

| UI handlers | Existing typed edit and behavior | Existing evidence |
| --- | --- | --- |
| Desktop repeat delay and interval | `replace_desktop_outputs` carries the complete `DesktopOutput` array with `DesktopAction::Repeat` delayMs/intervalMs; preserve stable port identity and action bounds. | `tests/ui/desktop-output-native.mjs` authors a repeat delay and checks native saved readback. |
| Processing tap edge and repeat frequency | `upsert_processing_node` carries the complete typed builtin operation rule, including edge/frequencyHz and matching input/output contracts. | `tests/ui/profile-key-transforms-native.mjs` edits tap edge and repeat frequency, copies the transform and checks saved values. |
| Virtual label, required, counts, axis range/fallback and remove | `replace_virtual_outputs` carries the complete output array, including layout and exact derived ports; omit the selected output to remove it. Include binding edits when removing connected controls. | `src/lib/profile-virtual-layout-editor-ui.test.mjs` checks IDs, count bounds, axis bounds and connected-input protection; `src/lib/profile-graph.test.mjs` checks exact typed virtual port contracts. |
| Transform middle-click deletion | `remove_processing_node` plus `remove_binding`/`upsert_binding` edits represents the resulting rewired graph; a full typed document replacement can express the same result. It is an authoring mutation, even though the gesture is UI-specific. | `src/lib/profile-signal-lanes-ui.test.mjs` checks left/right clicks do nothing, middle-click forwards the exact transform/lane, propagation is contained, and read-only prevents deletion. |

`tests/ui/mcp-software-scenarios.mjs#softwareScenarios` supplies actual MCP
prepare/save/readback, compiler agreement and competing-writer evidence for
the common authoring transport. The focused UI and mounted MCP tests cover
the variants described below.
`authoring.rs#typed_edits_reject_unknown_fields_and_keep_dangling_edges_for_diagnostics`
checks strict edits and retained diagnostics rather than silently repairing
every removed-node binding.

## Presentation and gestures

All eleven distinct `ControlConnectionBadge.svelte` anchors only open, close,
position or retain a tooltip, or stop pointer/click propagation. They do not
change routes, save a document, activate a profile or invoke a control.
`onpointerdown={middlePress}` likewise suppresses browser behavior; deletion
occurs separately through `onauxclick` as mapped above. No new MCP tooltip or
pointer-gesture tool is needed. The underlying saved endpoint graph is
available through `profile_get`. An authorized session with the mounted editor
can inspect its unsaved document through `profile_editor_read`.

`tests/ui/profile-control-connections-native.mjs` verifies actual tooltip
labels, focus/Enter/Escape, hover retention, viewport bounds and immediate
route-update recomputation without saving or actuating controls.
`src/lib/profile-control-connections.test.mjs` independently checks endpoint
labels, fan-out, converging paths and offline controls without graph mutation.

## Open and duplicate a mounted draft

`profile_editor_begin` opens a blank draft, an unsaved copy, or an exact saved
revision in Profiles. The mounted copy uses the same name selection as the
Profiles Duplicate button and starts with empty local assignments. The existing
`profile_duplicate` operation persists a copy immediately.

`tests/ui/mcp-mounted-profile-open.mjs` checks blank and copied identities,
saved base revisions, editor ownership and an unchanged library before Save.
The live test saves the copy, reads it back and checks that the original
profile is unchanged. `profile_editor_save` takes the mounted session and editor IDs, the
exact editor and saved base revisions, and the observed active owner. The
caller chooses `save-only` or `replace-own-active`. The latter follows desktop
Save when the profile owns the active run. The same mounted editor adopts the
committed base, and the receipt reports persistence and application separately.

The [Linux native follow-up](../verification/2026-12-12-linux-mcp-approvals.md#mounted-save-and-offline-inventory-follow-up)
confirmed that a prepared save leaves the active revision running. A mounted
Save with a missing mandatory input committed the document, preserved the
previous run and reported the failed application. Saving the repaired draft
then replaced the active run.

`profile_editor_discard` closes the exact editor revision and releases its
session. Dirty drafts require approval in the Cockpit review dialog. Read
`operation_status` with the original operation ID to recover the decision
and receipt. Discard preserves both saved and applied state.

## Mounted desktop and virtual output authoring

`tests/ui/mcp-mounted-profile-outputs.mjs` uses the real MCP client and mounted
Profiles editor. One typed edit sets keyboard repeat delay and interval and a
virtual controller's label, required flag, control counts, axis range and
neutral value. The editor displays the values from the draft. A rejected
subminimum interval leaves the entire draft unchanged, and undo and redo
restore the exact draft hashes. The session fixture then saves the profile and
reads both output definitions through `profile_get`, with the prior runtime
owner unchanged.

This scenario qualifies editing and persistence. Virtual output activation
still requires an eligible backend slot with the exact layout. The separate
activation scenario uses a profile with no workstation-specific outputs.

## Mounted processing and vehicle routes

`tests/ui/mcp-mounted-profile-vehicle-routes.mjs` uses typed edits to put a
release-triggered tap and a 7.5 Hz repeat in separate vehicle scopes. Both
routes can use the same keyboard input because only one vehicle scope runs
at a time. The mounted editor displays each transform's parameters. Native
Save rejects a cross-vehicle connection, and undo restores the exact valid
draft. A separate edit removes the tap, reconnects the original source to the
keyboard, and preserves both the source's vehicle membership and the other
route. The session fixture restores both transforms, saves and reads back
their settings, routes, and vehicle memberships through MCP.

The fixture then assigns the first logical source to an offline controller.
It rejects a missing port pin without changing the draft hash, then supplies
the complete local assignment with the observed port and expected contract
hash. The session test compares the draft and saved assignment and checks
that a portable export preserves the graph without the local controller ID.
The second input remains unassigned. Simulator detection, telemetry and
physical output are outside this authoring scenario.
