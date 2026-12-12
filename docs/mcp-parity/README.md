# Cockpit workflow and MCP parity

Use this inventory when adding a portal control, implementing a typed MCP adapter, or deciding what the
embedded assistant can report to its user. The audit starts at committed `3f4dbe69`. A row describes
an observable workflow, its UI entry point and native owner, current tools, inputs, results, effects,
guards, lifecycle and acceptance scenario. Several buttons can share a workflow when they use the same
document edit, native admission and readback.

| Workflow area | Inventory | Implementation contract |
| --- | --- | --- |
| Profiles, working copies, graph editing, learning, game library and integrations, devices, calibration, debug and installers | [Core workflows](inventory-core.json) | [Editor, game, device and installer proposals](core-contracts.md) |
| Companion identity, listener, designer, publication, firmware, local preferences, activity, backups and MCP administration | [Companion and settings workflows](inventory-other.json) | [Authoring and settings contracts](other-contracts.md) |
| Assistant settings, ACP adapters, chat and approval | [Assistant workflows](inventory-assistant.json) | [Assistant contracts and tests](contracts-assistant.json) |
| Cross-cutting authority, approval, providers and progress | [Shared native contracts](execution.md) | [Development and CI check](GUARD.md) |

**Supported** means the current typed path can produce the workflow's specified outcome, subject to the
same platform and device restrictions. **Partial** identifies a difference in inputs, state visible to
the editor, effects or lifecycle. **Missing** means the corresponding typed operation is absent.
The scenarios specify what to observe. See the [Windows verification record](verification.md)
and [automated Linux approval checks](../verification/2026-12-12-linux-mcp-approvals.md)
for executed checks.

## Where behavior differs today

* In Profiles, New and Copy create an unsaved working copy. MCP create and duplicate immediately persist
  a library entry. The UI's Save can replace its own active run after committing the document. MCP
  prepared save persists the graph and assignments while the existing applied revision keeps running.
  Preserve both outcomes, including a successful save followed by a failed application.
* A companion designer workspace read returns committed authoring data. MCP compilation provides
  private jobs, resource diagnostics, cancellation, and artifact reads for the Browser target.
  Local Try uses the shared behavior reducer with a private simulated clock. Unsaved editor state
  remains separate. A workspace commit and later host selection
  have separate outcomes.
* Game launch, inventory cleanup, gateway controller layout, standalone device actions
  and simulated inputs have typed tools. Cleanup and simulated-device qualification
  remain partial. Protected driver actions preserve the Windows elevation step.
* The MCP administration panel manages external access. Desktop controls own Assistant
  conversations, permission mode, connection testing and protected access decisions.
  An adapter handles its own sign-in. Direct external MCP works with the Assistant off.

## Reading a workflow

Use the running credential's `tools/list` for exact currently callable schemas and the inventory to
trace their effect. A UI file picker maps to validated typed document or bounded upload data. A copy
button maps to the corresponding typed result. Screen navigation, zoom and keyboard focus are local
presentation unless they change retained settings, authoring state, selection or output. Observe a
native revision, owner, device acknowledgement or job outcome before claiming a change.

Manual UI, MCP and provider adapters must share native authorization and availability. For example, new
ESP32 pairing is gated by deferred renderer work and mobile authentication by protected-store and
lifecycle qualification. Both interfaces must expose the applicable reason. Existing software tests
cannot grant physical output readiness.
