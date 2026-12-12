use super::*;

#[derive(Clone)]
pub(in crate::mcp_tools) enum TargetEvidence {
    Profile {
        owner: Value,
    },
    ProfileReset {
        hash: String,
        owner: Value,
    },
    DriverUtility {
        hash: String,
        owner: Value,
    },
    DriverInstall(Arc<crate::gateways::DriverInstallPlan>),
    RetiredOutput {
        reference: crate::profile_retired_recovery::JournalRef,
    },
    CompanionPairing(osg_companion_service::PairingApproval),
    CompanionRevocation(osg_companion_service::CompanionRevocation),
    CompanionListener(crate::companion_host::ListenerApproval),
    CompanionAssignment {
        action: ApprovalAction,
        plan: osg_companion_service::CompanionAssignmentChange,
    },
    CompanionPrune {
        plan: osg_companion_service::CompanionPrune,
        request: Arc<Value>,
    },
    CompanionPublishSelection {
        plan: Arc<osg_companion_service::CompanionSelectionApproval>,
        request: Arc<Value>,
    },
    CompanionFirmwareFlash(Arc<crate::companion_host::FlashApproval>),
    CompanionUsbForget(Arc<crate::companion_host::UsbForgetApproval>),
    CompanionUsbProvision(Arc<crate::companion_host::UsbProvisionApproval>),
    Game,
    GameLaunch {
        arguments: Arc<Value>,
    },
    GameArtworkReset,
    DesktopOutputSettings(Arc<crate::gateways::DesktopSettingsApproval>),
    ProcessMonitor(Arc<crate::gateways::ProcessMonitorApproval>),
    GameIntegrationRemoval {
        plan: crate::games::IntegrationRemovalPlan,
        folder: Option<String>,
    },
    Discovery {
        actions: Arc<Value>,
        plan: String,
    },
    TagDefinitions {
        arguments: Arc<Value>,
    },
    ActivityClear,
    ActivityRetention {
        days: u32,
    },
    Integration(IntegrationChange),
    Backup {
        action: BackupAction,
        epoch: String,
    },
    StorageRestart(crate::persistence::backup::RestartApproval),
    HidRecordingDiscard(osg_controller_input::HidRecordingDiscard),
    DesignerDiscard,
    ProfileEditorDiscard,
    ControllerIdentity {
        action: ApprovalAction,
        plan: Arc<crate::gateways::ControllerIdentityPlan>,
    },
    DeviceHistoryRemove {
        client: String,
    },
    GatewayHistoryRemove {
        client: String,
    },
    DeviceCleanup(Arc<super::device_cleanup_batch::Batch>),
    GatewayModuleForget(Arc<crate::gateways::GatewayModuleForget>),
    GatewayControllerLifecycle {
        action: ApprovalAction,
        plan: Arc<crate::gateways::ControllerLifecyclePlan>,
    },
    StandaloneDeviceAction(Arc<crate::gateways::StandaloneActionApproval>),
    UsbConfiguration {
        plan: Arc<crate::module_usb::UsbConfigurationApproval>,
        owner: Option<crate::profile_session::RunOwner>,
    },
    CanConfiguration {
        gateway: String,
        plan: Arc<crate::stm32::CanConfigurationApproval>,
        owner: Option<crate::profile_session::RunOwner>,
    },
}

pub(crate) struct ApprovalPrompt {
    pub(crate) action: ApprovalAction,
    pub(crate) operation: String,
    pub(crate) proposal: String,
    pub(crate) target: String,
    pub(crate) name: String,
    pub(crate) revision: u64,
    pub(crate) expires: Instant,
    pub(super) selection_requires_review: bool,
}

impl ApprovalPrompt {
    pub(crate) fn permits_automatic_approval(&self, args: &Value) -> bool {
        !self.selection_requires_review && self.action.permits_automatic_approval(args)
    }
}
