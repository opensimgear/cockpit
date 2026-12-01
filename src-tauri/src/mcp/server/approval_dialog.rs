//! Native confirmation for protected MCP operations.

use crate::mcp_tools::{ApprovalAction, BackupAction, IntegrationAction};
pub(super) fn details(
    action: ApprovalAction,
    name: &str,
    id: &str,
    revision: u64,
) -> (&'static str, &'static str, &'static str, String) {
    let (title, approve, deny, target, revision_label, consequence) = match action {
        ApprovalAction::ProfileDelete => (
            "Approve profile deletion?", "Delete profile", "Keep profile", "Profile", "Saved revision",
            "Deleting this profile cannot be undone.",
        ),
        ApprovalAction::ProfileReset => (
            "Reset the saved profile library?", "Reset library", "Keep profiles", "", "",
            "Cockpit will replace the saved library with Default and discard its local assignments and virtual slot pins. This action cannot be undone.",
        ),
        ApprovalAction::DriverUtility => (
            "Open the driver configuration utility?", "Open utility", "Cancel", "", "",
            "Cockpit will ask Windows to open the reviewed installed utility. Windows may require elevation. Changes made in the utility can affect device configuration.",
        ),
        ApprovalAction::DriverInstall => (
            "Install the reviewed driver package?", "Continue to Windows", "Cancel", "", "",
            "Windows will ask for administrator consent to run the bundled installer. Setup can change system drivers and require a Windows restart.",
        ),
        ApprovalAction::RetiredOutputAcknowledge => (
            "Approve dismissing retained output recovery?", "Dismiss recovery record", "Keep recovery record", "Retained output", "Owner generation",
            "Cockpit will acknowledge this uncertain record and stop offering it for recovery. This action sends no output. Review the device state before dismissing the record.",
        ),
        ApprovalAction::CompanionPairing => (
            "Approve companion pairing?", "Pair companion", "Keep pending", "Pairing request", "Companion host revision",
            "Cockpit will grant this installation a companion credential.",
        ),
        ApprovalAction::CompanionRevocation => (
            "Approve companion revocation?", "Revoke access", "Keep access", "Companion", "Companion host revision",
            "Cockpit will revoke this installation’s credential, remove its saved assignments, and disconnect its sessions.",
        ),
        ApprovalAction::CompanionListener => (
            "Approve companion listener change?", "Apply change", "Keep settings", "Companion listener", "Settings revision",
            "Enabling the listener allows companion connections at the approved endpoint. Disabling it disconnects active companions.",
        ),
        ApprovalAction::CompanionAssign => (
            "Approve companion assignment?", "Assign panel", "Keep settings", "Controller instance", "Companion host revision",
            "Cockpit will give the selected installation access to the panel and release any session using this assignment.",
        ),
        ApprovalAction::CompanionUnassign => (
            "Approve removing the companion assignment?", "Remove assignment", "Keep assignment", "Controller instance", "Companion host revision",
            "Cockpit will remove the saved assignment and release its active session.",
        ),
        ApprovalAction::CompanionTakeover => (
            "Approve transferring the companion assignment?", "Transfer assignment", "Keep assignment", "Controller instance", "Companion host revision",
            "Cockpit will transfer access to the selected installation and release the current session.",
        ),
        ApprovalAction::CompanionPrune => (
            "Approve removing companion publications?", "Remove publications", "Keep publications", "Companion publications", "Companion host revision",
            "Cockpit will delete all unreferenced publications in this batch and the saved panel heads they represent.",
        ),
        ApprovalAction::GameRemove => (
            "Approve game removal?", "Remove game", "Keep game", "Game", "Library revision",
            "Cockpit will remove this game registration and its saved installations from the library. The installed game files stay on disk.",
        ),
        ApprovalAction::GameLaunch => (
            "Approve game launch?", "Launch game", "Keep current state", "Launch details", "Selected profile revision",
            "Cockpit will activate the selected profile and launch the registered game. This can replace the current active profile.",
        ),
        ApprovalAction::GameArtworkReset => (
            "Approve resetting game artwork?", "Reset artwork", "Keep artwork", "Game", "Library revision",
            "Cockpit will remove the saved artwork override and use the game's default background.",
        ),
        ApprovalAction::DesktopOutputSettings => (
            "Approve changing desktop output settings?", "Save settings", "Keep settings", "Desktop output", "Native admission generation",
            "Cockpit stops an applied profile before saving. Apply a profile separately to start keyboard and mouse output.",
        ),
        ApprovalAction::ProcessMonitorEnable => (
            "Approve game process monitoring?", "Allow monitoring", "Keep stopped", "Game", "Monitor cancel generation",
            "Cockpit requests Windows permission to monitor the selected game process. Windows may show a separate consent dialog.",
        ),
        ApprovalAction::GameIntegrationRemove => (
            "Approve game integration removal?", "Remove integration", "Keep integration", "Game integration", "Library revision",
            "Cockpit will remove the saved provider settings. For DCS, it will also queue removal of Cockpit-managed integration files.",
        ),
        ApprovalAction::DiscoveryApply => (
            "Approve discovery changes?", "Apply changes", "Keep library", "Discovery scan", "Library revision",
            "This approval applies the complete MCP discovery batch, including the removal or replacement of saved installations.",
        ),
        ApprovalAction::TagDefinitions => (
            "Approve tag deletion?", "Apply tag changes", "Keep tags", "Game taxonomy", "Library revision",
            "This change deletes saved tag definitions and removes their assignments from games.",
        ),
        ApprovalAction::ActivityClear => (
            "Approve clearing activity?", "Clear activity", "Keep activity", "Activity history", "Last event included",
            "This deletes the activity saved when the request was made. Newer events stay in the log.",
        ),
        ApprovalAction::ActivityRetention => (
            "Approve shorter Activity retention?", "Apply change", "Keep settings", "Activity retention", "Retention revision",
            "Cockpit will delete events older than the proposed period and apply the shorter retention period to future activity.",
        ),
        ApprovalAction::Integration(IntegrationAction::Listener) => (
            "Approve MCP listener change?", "Apply change", "Keep settings", "MCP listener", "Settings revision",
            "Changing the port or disabling the listener disconnects existing MCP clients.",
        ),
        ApprovalAction::Integration(IntegrationAction::Revoke) => (
            "Approve MCP credential revocation?", "Revoke credential", "Keep credential", "MCP credential", "Settings revision",
            "Revoking this credential ends its access and retires work waiting for its approval.",
        ),
        ApprovalAction::Integration(IntegrationAction::Create) => (
            "Approve creating an MCP credential?", "Create credential", "Keep settings", "New MCP credential", "Settings revision",
            "This grants the named client the displayed access. Open Settings → AI integration to show the new token.",
        ),
        ApprovalAction::Integration(IntegrationAction::Rotate) => (
            "Approve replacing an MCP token?", "Replace token", "Keep token", "MCP credential", "Settings revision",
            "This ends access for the current token. Open Settings → AI integration to show the replacement.",
        ),
        ApprovalAction::Integration(IntegrationAction::ApiProviderRemove) => (
            "Approve removing the API connection?", "Remove connection", "Keep connection",
            "API connection", "Saved revision",
            "Cockpit will remove the saved connection and its protected key. If this provider is active, its current assistant turn stops and the drawer requires setup.",
        ),
        ApprovalAction::Integration(IntegrationAction::ApiProviderEnroll) => (
            "Approve saving the API connection?", "Test and save", "Decline", "API connection",
            "Saved revision",
            "Cockpit will send a test request to the displayed endpoint using the key you enter. On success, Cockpit will save this connection and its protected key.",
        ),
        ApprovalAction::Integration(IntegrationAction::ApiProviderProbeDraft) => (
            "Approve testing this API connection?", "Test connection", "Decline", "API connection draft",
            "Saved revision",
            "Cockpit uses the entered key once to check streamed function-tool support at the displayed endpoint and model. This synthetic request may incur provider usage.",
        ),
        ApprovalAction::Backup(BackupAction::Remove) => (
            "Approve backup removal?", "Remove backup", "Keep backup", "Backup", "Inventory revision",
            "Cockpit will remove this saved backup. It will no longer be available to restore.",
        ),
        ApprovalAction::Backup(BackupAction::Restore) => (
            "Approve backup restore?", "Queue restore", "Keep current data", "Backup", "Inventory revision",
            "Cockpit will stop native workers. On the next restart, this backup will replace saved settings and content and invalidate previous credentials.",
        ),
        ApprovalAction::StorageRestart => (
            "Approve restarting Cockpit for restore?", "Restart Cockpit", "Keep Cockpit open", "Backup", "Queued restore revision",
            "Cockpit will restart and attempt to apply the queued backup. The restore replaces saved settings and content and invalidates previous credentials.",
        ),
        ApprovalAction::HidRecordingDiscard => (
            "Approve discarding the HID recording?", "Discard recording", "Keep recording", "HID interface", "Archived entries",
            "Cockpit will release this sealed recording. It will no longer be available to export.",
        ),
        ApprovalAction::DesignerDiscard => (
            "Approve discarding the designer draft?", "Discard draft", "Keep draft", "Designer", "Editor revision",
            "Cockpit will discard the unsaved changes in this widget or panel editor and close it. Saved widgets and panels stay in the workspace.",
        ),
        ApprovalAction::ProfileEditorDiscard => (
            "Approve discarding the profile draft?", "Discard draft", "Keep draft", "Profile editor", "Editor revision",
            "Cockpit will discard the unsaved changes in this profile editor and close it. Saved profiles stay in the workspace.",
        ),
        ApprovalAction::ControllerIdentity(crate::gateways::ControllerIdentityEdit::Reassign) => (
            "Approve reassigning this controller connection?", "Reassign connection", "Keep both identities", "", "",
            "Cockpit will keep the remembered identity and retire the connected controller's current identity. Profiles assigned to the retired identity may need to be updated.",
        ),
        ApprovalAction::ControllerIdentity(crate::gateways::ControllerIdentityEdit::Forget) => (
            "Approve forgetting this offline controller?", "Forget controller", "Keep controller", "", "",
            "Cockpit will remove this remembered controller identity. Saved profiles assigned to it may need to be updated.",
        ),
        ApprovalAction::StandaloneDeviceAction => (
            "Approve this device action?", "Run action", "Cancel", "", "",
            "Cockpit will send the reviewed command once. The action can change the module’s outputs.",
        ),
        ApprovalAction::GatewayControllerLifecycle { layout: false } => (
            "Approve changing this gateway controller?", "Change controller", "Keep controller", "", "",
            "The change can affect USB controller order and game bindings. A legacy gateway stages registration changes until you approve applying its layout.",
        ),
        ApprovalAction::GatewayControllerLifecycle { layout: true } => (
            "Approve applying this gateway layout?", "Apply layout", "Keep layout", "", "",
            "Cockpit will reconnect the gateway to publish its pending USB controller layout. Check your game bindings afterward.",
        ),
        ApprovalAction::GatewayModuleForget => (
            "Approve forgetting this offline gateway module?", "Forget module", "Keep module", "", "",
            "Cockpit will remove the reviewed module from the connected gateway roster.",
        ),
        ApprovalAction::GatewayHistoryRemove => (
            "Remove this offline gateway from local history?", "Clean up history", "Keep history", "", "",
            "Cockpit will remove the gateway and its dependent local entries. Independent routes and saved settings are preserved.",
        ),
        ApprovalAction::DeviceCleanup => (
            "Clean up the selected offline devices?", "Clean up", "Keep devices", "", "",
            "Cockpit checks each target again before removing it. Stopping cleanup keeps changes already committed.",
        ),
        ApprovalAction::DeviceHistoryRemove => (
            "Remove this row from local device history?", "Remove history", "Keep history", "Record", "History revision",
            "Cockpit will remove this local history entry. A live sighting can restore the entry. Device settings and profile bindings are preserved.",
        ),
        ApprovalAction::UsbConfiguration { reset: true } => (
            "Approve loading USB module defaults?", "Load defaults", "Keep draft", "USB module", "Configuration generation",
            "Cockpit will replace the current module draft with build defaults. Apply and save are separate actions.",
        ),
        ApprovalAction::UsbConfiguration { reset: false } => (
            "Approve discarding the USB module draft?", "Discard draft", "Keep draft", "USB module", "Configuration generation",
            "Cockpit will discard the draft on this module and restore the applied settings in its place.",
        ),
        ApprovalAction::CanConfiguration { reset: true } => (
            "Approve loading CAN module defaults?", "Load defaults", "Keep draft", "CAN module", "Configuration revision",
            "Cockpit will replace the current module draft with build defaults. Apply and save are separate actions.",
        ),
        ApprovalAction::CanConfiguration { reset: false } => (
            "Approve discarding the CAN module draft?", "Discard draft", "Keep draft", "CAN module", "Configuration revision",
            "Cockpit will discard the draft on this module and restore the applied settings in its place.",
        ),
        ApprovalAction::CompanionFirmwareFlash => (
            "Approve installing companion firmware?", "Install firmware", "Keep current firmware", "USB companion", "",
            "Cockpit will start the firmware installer for this USB device. Keep the device connected while it installs.",
        ),
        ApprovalAction::CompanionUsbForget => (
            "Approve clearing companion connection settings?", "Clear settings", "Keep settings", "USB companion", "",
            "Cockpit will clear saved connection settings on this device. Set up its connection again before using it.",
        ),
        ApprovalAction::CompanionUsbProvision => (
            "Approve USB companion setup?", "Apply settings", "Keep settings", "USB companion", "",
            "Cockpit will save the connection settings on this USB device.",
        ),
    };
    let summary = if matches!(
        action,
        ApprovalAction::Integration(
            IntegrationAction::ApiProviderEnroll | IntegrationAction::ApiProviderProbeDraft
        )
    ) {
        name.to_owned()
    } else if matches!(action, ApprovalAction::DeviceCleanup | ApprovalAction::ProfileReset) {
        name.lines().map(|line| bounded_display(line, 1_000)).collect::<Vec<_>>().join("\n")
    } else if matches!(action, ApprovalAction::GameIntegrationRemove | ApprovalAction::GameLaunch) {
        let line_count = if matches!(action, ApprovalAction::GameLaunch) { 5 } else { 2 };
        name.lines().take(line_count).map(|line| {
            line.chars().take(4_300).map(|ch| if ch.is_control() { ' ' } else { ch }).collect::<String>()
        }).collect::<Vec<_>>().join("\n")
    } else if action.is_conditional() || matches!(action, ApprovalAction::CompanionPrune | ApprovalAction::CompanionFirmwareFlash | ApprovalAction::CompanionUsbForget | ApprovalAction::CompanionUsbProvision | ApprovalAction::ControllerIdentity(_) | ApprovalAction::GatewayModuleForget | ApprovalAction::GatewayControllerLifecycle { .. } | ApprovalAction::StandaloneDeviceAction | ApprovalAction::GatewayHistoryRemove) {
        name.lines().take(7).map(|line| bounded_display(line, 1_000)).collect::<Vec<_>>().join("\n")
    } else if matches!(action, ApprovalAction::RetiredOutputAcknowledge | ApprovalAction::HidRecordingDiscard) {
        bounded_display(name, 180)
    } else if matches!(action, ApprovalAction::CompanionPairing | ApprovalAction::CompanionRevocation) {
        name.lines().take(4).map(|line| bounded_display(line, 120)).collect::<Vec<_>>().join("\n")
    } else if matches!(action, ApprovalAction::CompanionListener | ApprovalAction::UsbConfiguration { .. }) || action.is_companion_assignment() {
        name.lines().take(6).map(|line| bounded_display(line, 1_000)).collect::<Vec<_>>().join("\n")
    } else {
        bounded_display(name, 120)
    };
    let message = if revision_label.is_empty() {
        format!("{summary}\n\n{consequence}")
    } else {
        format!(
        "{target}: {summary}\n{target} ID: {}\n{revision_label}: {revision}\n\n{consequence}",
        bounded_display(id, match action {
            ApprovalAction::HidRecordingDiscard => 128,
            ApprovalAction::UsbConfiguration { .. } => 256,
            _ => 120,
        }),
        )
    };

    (title, approve, deny, message)
}

fn bounded_display(value: &str, max_chars: usize) -> String {
    let mut output = String::new();
    let mut chars = value.chars();
    for ch in chars.by_ref().take(max_chars) {
        if ch.is_control() || ch.is_whitespace() {
            if !output.ends_with(' ') {
                output.push(' ');
            }
        } else {
            output.push(ch);
        }
    }
    if chars.next().is_some() {
        output.push('…');
    }
    output.trim().to_owned()
}
