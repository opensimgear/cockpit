# Portal and companion timing sites

| Site | Category | Owner and trigger |
| --- | --- | --- |
| `apps/browser-companion/src/App.svelte:47` | Feedback presentation deadline | While feedback provenance is open and visible, wake at the next retained sample’s aging or expiry threshold. Closing or hiding the disclosure cancels its pending wake. |
| `apps/browser-companion/src/App.svelte:55,56,59` | Declaration | Handles for reconnect, active-session maintenance and preparation heartbeat cancellation. |
| `apps/browser-companion/src/App.svelte:109` | Reconnect | Retry a disconnected browser companion after its selected backoff. |
| `apps/browser-companion/src/App.svelte:165` | Lease deadline | Renew the exact preparing panel session 500 ms after its preceding heartbeat until preparation ends. |
| `apps/browser-companion/src/App.svelte:282` | Session deadlines | Schedule the next connected heartbeat, idle ping or feedback expiry while visible. |
| `apps/browser-companion/src/connection-worker.ts:8,9` | Declaration | Handles for the worker's next deadline and reconnect cancellation. |
| `apps/browser-companion/src/connection-worker.ts:20` | Session deadline | Wake the socket worker for the next local or caller-owned maintenance deadline. |
| `apps/browser-companion/src/connection-worker.ts:38` | Reconnect | Retry a failed worker WebSocket after one second while the worker still owns the connection. |
| `apps/browser-companion/src/socket-transport.ts:31` | Declaration | A pending request owns one reply and its timeout. |
| `apps/browser-companion/src/socket-transport.ts:41` | Operation deadline | Close the candidate WebSocket if connection establishment exceeds three seconds. |
| `apps/browser-companion/src/socket-transport.ts:65` | Operation deadline | Fail the pending request and close the socket after a four-second reply timeout. |
| `apps/browser-companion/src/transport.ts:32` | Declaration | Own the optional worker startup fallback handle. |
| `apps/browser-companion/src/transport.ts:63` | Startup deadline | Switch to the direct transport once if the worker fails its startup handshake. |
| `apps/companion-esp32/boards/sunton-3248s035r/board.c:93,103` | Hardware startup | Display power-on command settling delays in the board initialization sequence. |
| `apps/companion-esp32/boards/waveshare-lcd7/board.c:177,179,181,183` | Hardware startup | Display and touch pin/reset settling during board initialization. |
| `apps/companion-esp32/main/app_main.c:56` | Acquisition boundary | Both boards require GPIO interrupts for touch. Waveshare waits for INT, an early-report or fault retry, or the remaining 200 ms held-report deadline. Sunton samples held coordinates at 20 ms and remains unqualified pending a future hardware or firmware change. Both use 200 ms quiet lease checks. |
| `apps/companion-esp32/main/app_main.c:124` | Source wake | Display waits indefinitely for a committed notification when no drawing deadline is due. |
| `apps/companion-esp32/main/app_main.c:127` | Display deadline | The same display notification also wakes early during an exact feedback expiry or failed-render retry wait. |
| `apps/companion-esp32/network/client.c:938` | Network deadline | The network owner waits for UART and producer notifications or the next state-dependent link, lease or retry deadline. |
| `apps/companion-esp32/network/serial_wire.c:98` | I/O readiness | Wait for console input readiness or the direct request's original deadline. |
| `apps/companion-esp32/network/serial.c:17` | I/O readiness | The UART event queue blocks until the driver signals receive readiness. |
| `apps/companion/src-tauri/src/status_events.rs:32,35,37,40` | Fixture | Bound committed-status notification and quiet-period assertions. |
| `apps/companion/src-tauri/src/status_events.rs:68` | Source wake | Native companion status owner blocks until a committed update or stop. |
| `apps/companion/src/lib/lease-heartbeat.ts:10` | Declaration | Handle for one native companion lease deadline. |
| `apps/companion/src/lib/lease-heartbeat.ts:12` | Lease deadline | Renew the current companion lease at its scheduled deadline. |
| `packages/companion-ui/src/CompiledWidget.svelte:23` | Declaration | Handle for one widget timeout. |
| `packages/companion-ui/src/CompiledWidget.svelte:62` | Presentation | Request a frame for active widget animation. |
| `packages/companion-ui/src/CompiledWidget.svelte:71` | Widget deadline | Wake at the next scheduled widget state or cue deadline. |
| `packages/companion-ui/src/PanelCanvas.svelte:64` | Widget deadline | Advance the panel controller at its next authored transition. |
| `packages/companion-ui/src/PanelCanvas.svelte:70` | Presentation | Advance the derived presentation clock at the next visible feedback expiry boundary. Feedback replacement refreshes that clock before rendering; no periodic refresh is added. |
| `packages/widget-compiler/src/compiler.ts:88` | Cooperative yield | Yield between authored raster frames so an explicit compile can report progress and honor cancellation. |
| `scripts/native-gateway-bridge.mjs:86` | Operation deadline | Fail a timed-out browser-dev gateway request and retire the stalled native service. |
| `src/lib/activation-progress-presenter.ts:64` | Declaration | Handle for the local progress confirmation deadline. |
| `src/lib/activation-progress-presenter.ts:69` | Presentation | Injected scheduler for the progress presenter's confirmation deadline. Native observation owns progress data. |
| `src/lib/activity/ActivityPanel.svelte:28` | User debounce | Apply the search text 250 ms after the last edit. |
| `src/lib/companion-settings.ts:61` | Declaration | Handle for the next companion settings autosave. |
| `src/lib/companion-settings.ts:87` | User debounce | Flush an edited settings draft at the selected save deadline. |
| `src/lib/CompanionConnections.svelte:269` | Presentation | While visible, update the pairing countdown at the next second boundary or offer expiry. Native owns approval and expiry. |
| `src/lib/CompanionConnections.svelte:298` | Command recovery | Wait once after a finished USB flash for the board to re-enumerate before requesting connection. |
| `src/lib/companions/UsbProvisionApproval.svelte:25` | Declaration | Own the scheduled expiry handle for the current USB provisioning approval. |
| `src/lib/companions/UsbProvisionApproval.svelte:45` | Approval expiry | Expire the current USB provisioning approval at the server-provided proposal deadline. |
| `src/lib/CompiledCompanionDesigner.svelte:329` | Resource cleanup | Revoke the export blob URL after its download click. |
| `src/lib/controller-observations.ts:15` | Declaration | Testable interface for a display-frame callback. |
| `src/lib/controller-observations.ts:219` | Presentation | Present the first continuous report immediately and coalesce subsequent reports to the latest sample at the next frame. An empty frame reopens immediate presentation. Hiding cancels the frame and releases the preview reader. |
| `src/lib/game-read-models/test-fixture.mjs:38` | Fixture | Bound the test helper's wait for a read-model condition. |
| `src/lib/gateway-workspace.ts:65,66` | Lease deadline | Schedule or cancel renewal of editing claims already held by this client. Workspace data comes from the native observation. |
| `src/lib/GenericWidgetDesigner.svelte:220` | Resource cleanup | Revoke the compiled export blob URL after its download click. |
| `src/lib/notifications.ts:15` | Declaration | Handle and deadline for one dismissible notification. |
| `src/lib/notifications.ts:29` | Presentation | Dismiss the specific notification after its remaining visible duration. |
| `src/lib/profile-elk-runtime.ts:41` | Declaration | Handle for the current layout worker's deadline. |
| `src/lib/profile-elk-runtime.ts:46` | Operation deadline | Stop an explicit layout operation after 30 seconds. |
| `src/lib/profile-inspector/ControlConnectionBadge.svelte:13` | Declaration | Own the delayed hide handle for the connection-status popup. |
| `src/lib/profile-inspector/ControlConnectionBadge.svelte:27` | Presentation deadline | Hide the connection-status popup 160 ms after pointer exit only if the popup is not hovered and the control is not focused. |
| `src/lib/profile-vehicle-conflicts.ts:14` | User debounce | Coalesce profile conflict validation after an authored edit. |
| `src/lib/ProfileCanvas.svelte:61` | Presentation | Animate an explicit canvas camera transition. |
| `src/lib/ProfileCanvas.svelte:71` | Declaration | Handle for deciding a single connection click. |
| `src/lib/ProfileCanvas.svelte:255` | User debounce | Distinguish a single connection click from a double click. |
| `src/lib/ProfileCanvas.svelte:405` | Presentation | Coalesce pointer movement to one frame while dragging or wiring. |
| `src/lib/ProfileLibraryTools.svelte:17` | Resource cleanup | Revoke the downloaded profile's blob URL after its click. |

## HID inspector and replay

| Site | Category | Owner and trigger |
| --- | --- | --- |
| `src/lib/DebugHidInspector.svelte:37` | Opt-in diagnostic monitor | Read another display page after 250 ms only while the selected live session and monitor are active and the previous operation is idle. Native capture and recording continue independently. |
| `src/lib/hid-inspector/HidOperations.svelte:14` | Replay presentation | Advance the playback cursor against elapsed time after 50 ms while the user is playing an open recording. Completion, pause or cleanup cancels scheduling. |
| `src/lib/hid-inspector/HidOperations.svelte:26` | Resource cleanup | Revoke the downloaded recording URL after the export click. |
| `src/lib/hid-inspector/VjoyDebug.svelte:50` | Resource cleanup | Revoke the downloaded vJoy packet archive URL after export. |
| `src/lib/hid-inspector/VjoyDebug.svelte:63` | Opt-in diagnostic monitor | Schedule the next bounded page after 250 ms while the selected live vJoy view and monitor are active and idle. The SDK callback owns packet reception. |
