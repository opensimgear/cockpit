use super::{IntegrationAction, Value};
use crate::gateways::ControllerIdentityEdit;

#[derive(Clone, Copy)]
pub(crate) enum BackupAction {
    Remove,
    Restore,
}

#[derive(Clone, Copy)]
pub(crate) enum ApprovalAction {
    ProfileDelete,
    ProfileReset,
    DriverUtility,
    DriverInstall,
    RetiredOutputAcknowledge,
    CompanionPairing,
    CompanionRevocation,
    CompanionListener,
    CompanionAssign,
    CompanionUnassign,
    CompanionTakeover,
    CompanionPrune,
    CompanionPublishSelection,
    CompanionFirmwareFlash,
    CompanionUsbForget,
    CompanionUsbProvision,
    GameRemove,
    GameLaunch,
    GameArtworkReset,
    DesktopOutputSettings,
    ProcessMonitorEnable,
    GameIntegrationRemove,
    DiscoveryApply,
    TagDefinitions,
    ActivityClear,
    ActivityRetention,
    Integration(IntegrationAction),
    Backup(BackupAction),
    StorageRestart,
    HidRecordingDiscard,
    DesignerDiscard,
    ProfileEditorDiscard,
    ControllerIdentity(ControllerIdentityEdit),
    DeviceHistoryRemove,
    GatewayHistoryRemove,
    DeviceCleanup,
    GatewayModuleForget,
    GatewayControllerLifecycle { layout: bool },
    StandaloneDeviceAction,
    UsbConfiguration { reset: bool },
    CanConfiguration { reset: bool },
}

impl ApprovalAction {
    pub(crate) fn for_call(name: &str, args: &Value) -> Option<Self> {
        match (name, args["action"].as_str()) {
            ("usb_module_config_change", Some("reset")) => Some(Self::UsbConfiguration { reset: true }),
            ("usb_module_config_change", Some("discard")) => Some(Self::UsbConfiguration { reset: false }),
            ("gateway_config_change", Some("reset")) => Some(Self::CanConfiguration { reset: true }),
            ("gateway_config_change", Some("discard")) => Some(Self::CanConfiguration { reset: false }),
            ("game_background_save", _) if args.get("path") == Some(&Value::Null) => Some(Self::GameArtworkReset),
            ("local_settings_save", _) if args["scope"] == "desktop" => Some(Self::DesktopOutputSettings),
            ("companion_publish_commit", _) if args["selection"].get("companionIds").is_some() => Some(Self::CompanionPublishSelection),
            _ => Self::from_tool(name),
        }
    }

    pub(crate) fn from_tool(name: &str) -> Option<Self> {
        match name {
            "profile_delete" => Some(Self::ProfileDelete),
            "profile_reset" => Some(Self::ProfileReset),
            "optional_driver_utility_open" => Some(Self::DriverUtility),
            "optional_dependency_install" => Some(Self::DriverInstall),
            "profile_retired_recovery_acknowledge" => Some(Self::RetiredOutputAcknowledge),
            "companion_approve" => Some(Self::CompanionPairing),
            "companion_revoke" => Some(Self::CompanionRevocation),
            "companion_listener_save" => Some(Self::CompanionListener),
            "companion_assign" => Some(Self::CompanionAssign),
            "companion_unassign" => Some(Self::CompanionUnassign),
            "companion_takeover" => Some(Self::CompanionTakeover),
            "companion_prune" => Some(Self::CompanionPrune),
            "companion_usb_flash" => Some(Self::CompanionFirmwareFlash),
            "companion_usb_forget" => Some(Self::CompanionUsbForget),
            "companion_usb_provision" => Some(Self::CompanionUsbProvision),
            "game_process_monitor_enable" => Some(Self::ProcessMonitorEnable),
            "game_remove" => Some(Self::GameRemove),
            "game_launch" => Some(Self::GameLaunch),
            "game_integration_remove" => Some(Self::GameIntegrationRemove),
            "game_discovery_apply" => Some(Self::DiscoveryApply),
            "game_tag_definitions_save" => Some(Self::TagDefinitions),
            "activity_clear" => Some(Self::ActivityClear),
            "activity_settings_save" => Some(Self::ActivityRetention),
            "mcp_settings_update" => Some(Self::Integration(IntegrationAction::Listener)),
            "mcp_credential_revoke" => Some(Self::Integration(IntegrationAction::Revoke)),
            "mcp_credential_create" => Some(Self::Integration(IntegrationAction::Create)),
            "mcp_credential_rotate" => Some(Self::Integration(IntegrationAction::Rotate)),
            "storage_remove" => Some(Self::Backup(BackupAction::Remove)),
            "storage_restore" => Some(Self::Backup(BackupAction::Restore)),
            "storage_restart" => Some(Self::StorageRestart),
            "controller_hid_record_discard" => Some(Self::HidRecordingDiscard),
            "designer_editor_discard" => Some(Self::DesignerDiscard),
            "profile_editor_discard" => Some(Self::ProfileEditorDiscard),
            "controller_reassign" => Some(Self::ControllerIdentity(ControllerIdentityEdit::Reassign)),
            "controller_forget" => Some(Self::ControllerIdentity(ControllerIdentityEdit::Forget)),
            "device_history_remove" => Some(Self::DeviceHistoryRemove),
            "gateway_history_remove" => Some(Self::GatewayHistoryRemove),
            "devices_cleanup_apply" => Some(Self::DeviceCleanup),
            "gateway_module_forget" => Some(Self::GatewayModuleForget),
            "gateway_controller_change" => Some(Self::GatewayControllerLifecycle { layout: false }),
            "gateway_layout_apply" => Some(Self::GatewayControllerLifecycle { layout: true }),
            "device_action_invoke" => Some(Self::StandaloneDeviceAction),
            _ => None,
        }
    }

    pub(crate) fn is_conditional(self) -> bool {
        matches!(self, Self::DiscoveryApply | Self::TagDefinitions | Self::ActivityRetention | Self::DesignerDiscard | Self::ProfileEditorDiscard | Self::CompanionPublishSelection)
    }

    /// Yolo delegates individual changes, never the authority to change access.
    /// Use the resolved native policy because the same tool can change either
    /// ordinary settings or access (for example desktop output authority).
    pub(in crate::mcp_tools) fn permits_automatic_approval(self, args: &Value) -> bool {
        use crate::mcp_tools::effects::{policy, Effect};
        // Unassigning a panel and erasing setup credentials are destructive
        // for Auto and also change access, just like publishing a new selection.
        if self.is_companion_assignment()
            || matches!(self, Self::CompanionUsbForget | Self::CompanionPublishSelection)
        {
            return false;
        }
        policy(self.tool()).is_some_and(|policy| policy.resolve(args) != Effect::Access)
    }

    pub(crate) fn tool(self) -> &'static str {
        match self {
            Self::ProfileDelete => "profile_delete",
            Self::ProfileReset => "profile_reset",
            Self::DriverUtility => "optional_driver_utility_open",
            Self::DriverInstall => "optional_dependency_install",
            Self::RetiredOutputAcknowledge => "profile_retired_recovery_acknowledge",
            Self::CompanionPairing => "companion_approve",
            Self::CompanionRevocation => "companion_revoke",
            Self::CompanionListener => "companion_listener_save",
            Self::CompanionAssign => "companion_assign",
            Self::CompanionUnassign => "companion_unassign",
            Self::CompanionTakeover => "companion_takeover",
            Self::CompanionPrune => "companion_prune",
            Self::CompanionPublishSelection => "companion_publish_commit",
            Self::CompanionFirmwareFlash => "companion_usb_flash",
            Self::CompanionUsbForget => "companion_usb_forget",
            Self::CompanionUsbProvision => "companion_usb_provision",
            Self::GameRemove => "game_remove",
            Self::GameLaunch => "game_launch",
            Self::GameArtworkReset => "game_background_save",
            Self::DesktopOutputSettings => "local_settings_save",
            Self::ProcessMonitorEnable => "game_process_monitor_enable",
            Self::GameIntegrationRemove => "game_integration_remove",
            Self::DiscoveryApply => "game_discovery_apply",
            Self::TagDefinitions => "game_tag_definitions_save",
            Self::ActivityClear => "activity_clear",
            Self::ActivityRetention => "activity_settings_save",
            Self::Integration(action) => action.tool(),
            Self::Backup(BackupAction::Remove) => "storage_remove",
            Self::Backup(BackupAction::Restore) => "storage_restore",
            Self::StorageRestart => "storage_restart",
            Self::HidRecordingDiscard => "controller_hid_record_discard",
            Self::DesignerDiscard => "designer_editor_discard",
            Self::ProfileEditorDiscard => "profile_editor_discard",
            Self::ControllerIdentity(edit) => edit.command(),
            Self::DeviceHistoryRemove => "device_history_remove",
            Self::GatewayHistoryRemove => "gateway_history_remove",
            Self::DeviceCleanup => "devices_cleanup_apply",
            Self::GatewayModuleForget => "gateway_module_forget",
            Self::GatewayControllerLifecycle { layout: false } => "gateway_controller_change",
            Self::GatewayControllerLifecycle { layout: true } => "gateway_layout_apply",
            Self::StandaloneDeviceAction => "device_action_invoke",
            Self::UsbConfiguration { .. } => "usb_module_config_change",
            Self::CanConfiguration { .. } => "gateway_config_change",
        }
    }
}
