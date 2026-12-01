use super::{approval::TargetEvidence, operation_ledger::Proposal, ApprovalAction, BackupAction, IntegrationChange};
use osg_persistence::NewActivityEvent;
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(super) enum Stage {
    Proposed,
    Approved,
    Declined,
    Cancelled,
    Expired,
    Stale,
    Busy,
    Completed,
    Uncertain,
    Failed,
}

pub(super) fn event(operation: &str, proposal: &Proposal, stage: Stage) -> Option<NewActivityEvent> {
    let operation = Uuid::parse_str(operation).ok()?;
    let proposal_id = Uuid::parse_str(&proposal.id).ok()?;
    let target = if matches!(proposal.evidence, TargetEvidence::DriverUtility { .. } | TargetEvidence::DriverInstall(_)) {
        match proposal.target.as_str() {
            "vjoy" | "hidhide" => proposal.target.clone(),
            _ => return None,
        }
    } else if matches!(proposal.evidence, TargetEvidence::ProfileReset { .. }) {
        "profile-library".into()
    } else if matches!(proposal.evidence, TargetEvidence::ActivityClear) {
        "activity-history".into()
    } else if matches!(proposal.evidence, TargetEvidence::ActivityRetention { .. }) {
        "activity-retention".into()
    } else if matches!(proposal.evidence, TargetEvidence::RetiredOutput { .. }) {
        "retained-output".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionPairing(_)) {
        "companion-pairing".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionRevocation(_)) {
        "companion-revocation".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionListener(_)) {
        "companion-listener".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionAssignment { .. }) {
        "companion-assignment".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionPrune { .. }) {
        "companion-publications".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionFirmwareFlash(_)) {
        "companion-usb-firmware".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionUsbForget(_)) {
        "companion-usb-settings".into()
    } else if matches!(proposal.evidence, TargetEvidence::CompanionUsbProvision(_)) {
        "companion-usb-provision".into()
    } else if matches!(proposal.evidence, TargetEvidence::DesktopOutputSettings(_)) {
        "desktop-output-settings".into()
    } else if matches!(proposal.evidence, TargetEvidence::HidRecordingDiscard(_)) {
        "hid-recording".into()
    } else if matches!(proposal.evidence, TargetEvidence::StandaloneDeviceAction(_)) {
        "standalone-device-action".into()
    } else if matches!(proposal.evidence, TargetEvidence::GatewayControllerLifecycle { .. }) {
        "gateway-controller-layout".into()
    } else if matches!(proposal.evidence, TargetEvidence::GatewayModuleForget(_)) {
        "gateway-module".into()
    } else if matches!(proposal.evidence, TargetEvidence::GatewayHistoryRemove { .. }) {
        "gateway-history".into()
    } else if matches!(proposal.evidence, TargetEvidence::DeviceCleanup(_)) {
        "device-cleanup".into()
    } else if matches!(proposal.evidence, TargetEvidence::DeviceHistoryRemove { .. }) {
        "device-history".into()
    } else if matches!(proposal.evidence, TargetEvidence::UsbConfiguration { .. }) {
        "usb-module-configuration".into()
    } else if matches!(proposal.evidence, TargetEvidence::CanConfiguration { .. }) {
        "can-module-configuration".into()
    } else if matches!(proposal.evidence, TargetEvidence::Integration(IntegrationChange::Listener { .. })) {
        "mcp-listener".into()
    } else if matches!(proposal.evidence, TargetEvidence::Integration(IntegrationChange::Create { .. })) {
        "mcp-credentials".into()
    } else if matches!(proposal.evidence, TargetEvidence::Integration(IntegrationChange::ApiProviderRemove | IntegrationChange::ApiProviderEnroll { .. } | IntegrationChange::ApiProviderProbeDraft { .. })) {
        "assistant-api-provider".into()
    } else if matches!(proposal.evidence, TargetEvidence::Game | TargetEvidence::GameLaunch { .. } | TargetEvidence::GameArtworkReset | TargetEvidence::GameIntegrationRemoval { .. } | TargetEvidence::TagDefinitions { .. }) {
        osg_profiles::activation::valid_game_id(&proposal.target).then(|| proposal.target.clone())?
    } else {
        Uuid::parse_str(&proposal.target).ok()?.to_string()
    };
    let (action, category, label) = match &proposal.evidence {
        TargetEvidence::Profile { .. } => (ApprovalAction::ProfileDelete, "profiles", "Profile deletion"),
        TargetEvidence::ProfileReset { .. } => (ApprovalAction::ProfileReset, "profiles", "Profile library reset"),
        TargetEvidence::DriverUtility { .. } => (ApprovalAction::DriverUtility, "devices", "Driver configuration utility"),
        TargetEvidence::DriverInstall(_) => (ApprovalAction::DriverInstall, "devices", "Optional driver setup"),
        TargetEvidence::RetiredOutput { .. } => (ApprovalAction::RetiredOutputAcknowledge, "profiles", "Retained output acknowledgement"),
        TargetEvidence::CompanionPairing(_) => (ApprovalAction::CompanionPairing, "companions", "Companion pairing"),
        TargetEvidence::CompanionRevocation(_) => (ApprovalAction::CompanionRevocation, "companions", "Companion credential revocation"),
        TargetEvidence::CompanionListener(_) => (ApprovalAction::CompanionListener, "companions", "Companion listener change"),
        TargetEvidence::CompanionAssignment { action, .. } => (
            *action, "companions",
            match action {
                ApprovalAction::CompanionAssign => "Companion panel assignment",
                ApprovalAction::CompanionUnassign => "Companion assignment removal",
                _ => "Companion assignment transfer",
            },
        ),
        TargetEvidence::CompanionPrune { .. } => (
            ApprovalAction::CompanionPrune, "companions", "Companion publication pruning",
        ),
        TargetEvidence::CompanionFirmwareFlash(_) => (
            ApprovalAction::CompanionFirmwareFlash, "companions", "Companion firmware installation",
        ),
        TargetEvidence::CompanionUsbForget(_) => (
            ApprovalAction::CompanionUsbForget, "companions", "Companion USB settings removal",
        ),
        TargetEvidence::CompanionUsbProvision(_) => (
            ApprovalAction::CompanionUsbProvision, "companions", "Companion USB provisioning",
        ),
        TargetEvidence::Game => (ApprovalAction::GameRemove, "games", "Game removal"),
        TargetEvidence::GameLaunch { .. } => (ApprovalAction::GameLaunch, "games", "Game launch"),
        TargetEvidence::GameArtworkReset => (ApprovalAction::GameArtworkReset, "games", "Game artwork reset"),
        TargetEvidence::DesktopOutputSettings(_) => (ApprovalAction::DesktopOutputSettings, "configuration", "Desktop output settings change"),
        TargetEvidence::ProcessMonitor(_) => (ApprovalAction::ProcessMonitorEnable, "configuration", "Game process monitoring"),
        TargetEvidence::GameIntegrationRemoval { .. } => (ApprovalAction::GameIntegrationRemove, "integrations", "Game integration removal"),
        TargetEvidence::Discovery { .. } => (ApprovalAction::DiscoveryApply, "games", "Discovery Apply"),
        TargetEvidence::TagDefinitions { .. } => (ApprovalAction::TagDefinitions, "games", "Game tag deletion"),
        TargetEvidence::ActivityClear => (ApprovalAction::ActivityClear, "system", "Activity clear"),
        TargetEvidence::ActivityRetention { .. } => (ApprovalAction::ActivityRetention, "system", "Shorter Activity retention"),
        TargetEvidence::Integration(change) => (
            ApprovalAction::Integration(change.action()),
            "configuration",
            match change {
                IntegrationChange::Listener { .. } => "MCP listener change",
                IntegrationChange::Revoke => "MCP credential revocation",
                IntegrationChange::Create { .. } => "MCP credential creation",
                IntegrationChange::Rotate => "MCP credential rotation",
                IntegrationChange::ApiProviderRemove => "Saved API connection removal",
                IntegrationChange::ApiProviderEnroll { .. } => "Saved API connection enrollment",
                IntegrationChange::ApiProviderProbeDraft { .. } => "Unsaved API connection test",
            },
        ),
        TargetEvidence::Backup { action: BackupAction::Remove, .. } => (
            ApprovalAction::Backup(BackupAction::Remove), "configuration", "Backup removal",
        ),
        TargetEvidence::Backup { action: BackupAction::Restore, .. } => (
            ApprovalAction::Backup(BackupAction::Restore), "configuration", "Backup restore",
        ),
        TargetEvidence::StorageRestart(_) => (
            ApprovalAction::StorageRestart, "configuration", "Restart for queued backup restore",
        ),
        TargetEvidence::HidRecordingDiscard(_) => (
            ApprovalAction::HidRecordingDiscard, "devices", "HID recording discard",
        ),
        TargetEvidence::DesignerDiscard => (
            ApprovalAction::DesignerDiscard, "configuration", "Designer draft discard",
        ),
        TargetEvidence::ProfileEditorDiscard => (
            ApprovalAction::ProfileEditorDiscard, "configuration", "Profile editor draft discard",
        ),
        TargetEvidence::ControllerIdentity { action, .. } => (
            *action, "devices", if action.tool() == "controller_forget" { "Offline controller removal" } else { "Controller identity reassignment" },
        ),
        TargetEvidence::StandaloneDeviceAction(_) => (ApprovalAction::StandaloneDeviceAction, "devices", "Standalone device action"),
        TargetEvidence::GatewayControllerLifecycle { action, .. } => (*action, "devices", "Gateway controller layout change"),
        TargetEvidence::GatewayModuleForget(_) => (ApprovalAction::GatewayModuleForget, "devices", "Offline gateway module removal"),
        TargetEvidence::GatewayHistoryRemove { .. } => (ApprovalAction::GatewayHistoryRemove, "devices", "Offline gateway history cleanup"),
        TargetEvidence::DeviceCleanup(_) => (ApprovalAction::DeviceCleanup, "devices", "Device inventory cleanup"),
        TargetEvidence::DeviceHistoryRemove { .. } => (ApprovalAction::DeviceHistoryRemove, "devices", "Local device history removal"),
        TargetEvidence::UsbConfiguration { plan, .. } => (
            ApprovalAction::UsbConfiguration { reset: plan.reset() }, "devices",
            if plan.reset() { "USB configuration draft reset" } else { "USB configuration draft discard" },
        ),
        TargetEvidence::CanConfiguration { plan, .. } => (
            ApprovalAction::CanConfiguration { reset: plan.reset() }, "devices",
            if plan.reset() { "CAN configuration draft reset" } else { "CAN configuration draft discard" },
        ),
    };
    let (kind, level, outcome) = match stage {
        Stage::Proposed => ("proposed", "info", "requested desktop approval"),
        Stage::Approved => ("approved", "info", "received desktop approval"),
        Stage::Declined => ("declined", "info", "was declined on the desktop"),
        Stage::Cancelled => ("cancelled", "info", "was cancelled"),
        Stage::Expired => ("expired", "warning", "expired before native commit"),
        Stage::Stale => ("stale", "warning", "lost its original authority or target state"),
        Stage::Busy => ("busy", "warning", "could not open a second approval prompt"),
        Stage::Completed if matches!(action, ApprovalAction::Backup(BackupAction::Restore)) => {
            ("completed", "info", "was queued for restart")
        }
        Stage::Completed if matches!(action, ApprovalAction::StorageRestart) => {
            ("completed", "info", "was scheduled")
        }
        Stage::Completed if matches!(&proposal.evidence, TargetEvidence::GameIntegrationRemoval { plan, .. } if plan.queues_job()) => {
            ("completed", "info", "was accepted as a native job")
        }
        Stage::Completed if matches!(action, ApprovalAction::CompanionFirmwareFlash) => {
            ("completed", "info", "was accepted by the firmware worker")
        }
        Stage::Completed if matches!(action, ApprovalAction::DriverInstall) => {
            ("completed", "info", "was accepted as a native job")
        }
        Stage::Completed => ("completed", "info", "completed"),
        Stage::Uncertain => ("uncertain", "warning", "stopped before its native outcome could be confirmed"),
        Stage::Failed => ("failed", "error", "did not complete"),
    };
    let mut event = crate::activity::event(
        category, &format!("mcp_approval_{kind}"), level, format!("{label} {outcome}."),
        Some(target), Some(label.into()),
    );
    event.source = "mcp".into();
    let revision_label = match action {
        ApprovalAction::RetiredOutputAcknowledge => "Owner generation",
        ApprovalAction::HidRecordingDiscard => "Archived entries",
        ApprovalAction::DesignerDiscard => "Editor revision",
        ApprovalAction::ProfileEditorDiscard => "Editor revision",
        ApprovalAction::ControllerIdentity(_) => "Controller connection generation",
        ApprovalAction::UsbConfiguration { .. } => "Configuration generation",
        ApprovalAction::CanConfiguration { .. } => "Configuration revision",
        ApprovalAction::StandaloneDeviceAction => "Action catalogue revision",
        ApprovalAction::DesktopOutputSettings => "Native admission generation",
        ApprovalAction::ProcessMonitorEnable => "Monitor cancel generation",
        ApprovalAction::DeviceCleanup => "Selected targets",
        ApprovalAction::ProfileReset => "Saved profiles",
        _ => "Target revision",
    };
    event.detail = format!("Workflow {}\nOperation ID {operation}\nProposal ID {proposal_id}", action.tool());
    if !matches!(action, ApprovalAction::DriverUtility | ApprovalAction::DriverInstall | ApprovalAction::CompanionFirmwareFlash | ApprovalAction::CompanionUsbForget | ApprovalAction::CompanionUsbProvision | ApprovalAction::GatewayModuleForget | ApprovalAction::GatewayControllerLifecycle { .. }) {
        event.detail.push_str(&format!("\n{revision_label} {}", proposal.revision));
    }
    Some(event)
}
