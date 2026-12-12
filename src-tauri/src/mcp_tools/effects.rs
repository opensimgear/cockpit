//! Effect policy is independent of credential scope and MCP annotations.
use serde::Serialize;
use serde_json::Value;

/// Native dispatch, provider callbacks and operation receipts must all
/// reserve capacity for the same set of stop and cancellation requests.
pub(crate) fn is_urgent(name: &str) -> bool {
    matches!(
        name,
        "profile_stop"
            | "activation_cancel"
            | "profile_recover"
            | "operation_cancel"
            | "companion_usb_flash_cancel"
            | "companion_pair_cancel"
            | "companion_publish_abort"
            | "controller_hid_replay_upload_cancel"
            | "game_process_monitor_cancel"
            | "game_integration_cancel"
            | "profile_input_learn_cancel"
            | "profile_retired_recovery_provision_cancel"
            | "storage_cancel_create"
            | "designer_compile_cancel"
            | "designer_workspace_abort"
            | "designer_try_end"
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Effect {
    Read,
    Configuration,
    LiveDevice,
    Filesystem,
    Destructive,
    Access,
    Automatic,
}

#[derive(Clone, Copy, Serialize)]
#[serde(untagged)]
enum Argument {
    Text(&'static str),
    Boolean(bool),
    Null(()),
}

#[derive(Serialize)]
struct Override {
    path: &'static [&'static str],
    equals: Argument,
    effect: Effect,
}

#[derive(Serialize)]
pub(super) struct Policy {
    default: Effect,
    #[serde(skip_serializing_if = "<[Override]>::is_empty")]
    overrides: &'static [Override],
}

impl Policy {
    pub(super) fn resolve(&self, arguments: &Value) -> Effect {
        self.overrides
            .iter()
            .find(|rule| {
                let value = rule
                    .path
                    .iter()
                    .try_fold(arguments, |value, field| value.get(*field));
                match (value, rule.equals) {
                    (Some(value), Argument::Text(expected)) => value.as_str() == Some(expected),
                    (Some(value), Argument::Boolean(expected)) => value.as_bool() == Some(expected),
                    (Some(value), Argument::Null(())) => value.is_null(),
                    (None, _) => false,
                }
            })
            .map_or(self.default, |rule| rule.effect)
    }
}

const fn text(path: &'static [&'static str], equals: &'static str, effect: Effect) -> Override {
    Override {
        path,
        equals: Argument::Text(equals),
        effect,
    }
}

const CONTROLLER_LIFECYCLE_OVERRIDES: &[Override] = &[
    text(&["action"], "disable", Effect::Destructive),
    text(&["action"], "unregister", Effect::Destructive),
    text(&["action"], "register", Effect::Configuration),
];
const MODULE_OVERRIDES: &[Override] = &[
    text(&["action"], "reset", Effect::Destructive),
    text(&["action"], "discard", Effect::Destructive),
];
const LOCAL_SETTINGS_OVERRIDES: &[Override] = &[
    text(&["scope"], "selection-mode", Effect::Automatic),
    text(&["scope"], "game-rule", Effect::Automatic),
    text(&["scope"], "game-preference", Effect::Automatic),
    // Changes desktop-output authority and may stop the current profile.
    text(&["scope"], "desktop", Effect::Access),
];
const PUBLICATION_OVERRIDES: &[Override] = &[Override {
    path: &["saveAsLatest"],
    equals: Argument::Boolean(true),
    effect: Effect::LiveDevice,
}];
const BACKGROUND_OVERRIDES: &[Override] = &[Override {
    path: &["path"],
    equals: Argument::Null(()),
    effect: Effect::Destructive,
}];
const PROFILE_EDITOR_SAVE_OVERRIDES: &[Override] =
    &[text(&["apply"], "save-only", Effect::Configuration)];

/// Match only after the typed catalogue has resolved the tool name. A new
/// write needs an explicit classification before dispatch can admit it.
pub(super) fn policy(name: &str) -> Option<Policy> {
    use Effect::*;

    let default = match name {
        "companion_certificate_get"
        | "companion_firmware_check"
        | "companion_usb_ports"
        | "game_discovery_start"
        | "game_integration_check"
        | "controller_hid_get" => Read,

        "assistant_provider_select"
        | "assistant_models_save"
        | "controller_update"
        | "ui_preferences_save"
        | "desktop_autostart_set"
        | "widget_save"
        | "profile_create"
        | "profile_duplicate"
        | "profile_rename"
        | "profile_select"
        | "profile_import"
        | "profile_save_prepared"
        | "profile_prepared_discard"
        | "profile_editor_attach"
        | "profile_editor_begin"
        | "profile_editor_release"
        | "profile_editor_change"
        | "profile_editor_history"
        | "profile_virtual_slot_set"
        | "game_save"
        | "game_add"
        | "game_rescan"
        | "game_tags_save"
        | "game_installation_select"
        | "game_aircraft_resource"
        | "local_settings_save"
        | "companion_update"
        | "companion_publish_begin"
        | "companion_publish_chunk"
        | "companion_publish_commit"
        | "companion_publish_abort"
        | "designer_workspace_begin"
        | "designer_workspace_chunk"
        | "designer_workspace_commit"
        | "designer_workspace_abort"
        | "designer_compile_upload_begin"
        | "designer_compile_upload_chunk"
        | "designer_compile_start"
        | "designer_compile_cancel"
        | "designer_try_begin"
        | "designer_try_step"
        | "designer_try_end"
        | "designer_editor_attach"
        | "designer_editor_open"
        | "designer_editor_release"
        | "designer_editor_edit"
        | "designer_editor_prepare_save"
        | "designer_editor_upload_begin"
        | "designer_editor_upload_chunk"
        | "controller_hid_replay_upload_start"
        | "controller_hid_replay_upload_chunk"
        | "controller_hid_replay_upload_finish"
        | "controller_hid_replay_upload_cancel"
        | "controller_hid_replay_close"
        | "storage_cancel_create"
        | "operation_cancel"
        | "game_integration_cancel"
        | "profile_input_learn_cancel"
        | "workspace_client_renew" => Configuration,

        "optional_driver_utility_open"
        // Panel Save can update live companion assignments and an active profile.
        | "designer_editor_save"
        | "profile_editor_save"
        | "profile_apply"
        | "activation_cancel"
        | "profile_stop"
        | "profile_recover"
        | "profile_retired_recovery_recover"
        | "profile_retired_recovery_provision_recover"
        | "profile_retired_recovery_provision_cancel"
        | "profile_debug_controller_input"
        | "debug_device_change"
        | "controller_visibility_restore"
        | "profile_input_learn_start"
        | "gateway_session"
        | "gateway_config_change"
        | "usb_module_session"
        | "usb_module_config_change"
        | "game_process_monitor_cancel"
        | "companion_disconnect"
        | "companion_usb_connect"
        | "companion_usb_disconnect"
        | "companion_usb_scan"
        | "companion_usb_update_prepare"
        | "companion_usb_reconnect"
        | "companion_usb_arm"
        | "companion_usb_disarm"
        | "companion_usb_flash_cancel"
        | "controller_hid_open"
        | "controller_hid_close"
        | "controller_hid_record_start"
        | "controller_hid_record_stop"
        | "controller_vjoy_debug_open"
        | "controller_vjoy_debug_close"
        | "controller_vjoy_debug_record_start"
        | "controller_vjoy_debug_record_stop" => LiveDevice,

        "optional_dependency_install"
        | "storage_create"
        | "game_integration_setup"
        | "game_integration_recover"
        | "game_background_save" => Filesystem,

        // Discovery IDs are opaque; only the native scan knows which selected
        // rows remove or replace registrations. Treat the batch conservatively.
        "activity_clear"
        | "activity_settings_save"
        | "storage_remove"
        | "storage_restore"
        | "storage_restart"
        | "profile_delete"
        | "profile_retired_recovery_acknowledge"
        | "game_discovery_apply"
        | "game_tag_definitions_save"
        | "game_remove"
        | "game_launch"
        | "game_integration_remove"
        | "companion_unassign"
        | "companion_prune"
        | "companion_usb_flash"
        | "companion_usb_forget"
        | "designer_editor_discard"
        | "profile_editor_discard"
        | "controller_hid_record_discard" => Destructive,
        "profile_reset" | "controller_reassign" | "controller_forget" | "device_history_remove" | "gateway_history_remove" | "gateway_module_forget" | "devices_cleanup_apply" => Destructive,

        "mcp_settings_update"
        | "mcp_credential_create"
        | "mcp_credential_rotate"
        | "mcp_credential_revoke"
        | "companion_listener_save"
        | "companion_pair_offer"
        | "companion_pair_cancel"
        | "companion_approve"
        | "companion_revoke"
        | "companion_assign"
        | "companion_takeover"
        | "companion_usb_provision"
        | "game_process_monitor_enable" => Access,

        "gateway_controller_change" | "gateway_layout_apply" | "device_action_invoke" => LiveDevice,
        "controller_visibility_save" => Automatic,
        _ if !super::definitions::is_mutation(name) => Read,
        _ => return None,
    };
    let overrides = match name {
        "gateway_config_change" | "usb_module_config_change" => MODULE_OVERRIDES,
        "gateway_controller_change" => CONTROLLER_LIFECYCLE_OVERRIDES,
        "local_settings_save" => LOCAL_SETTINGS_OVERRIDES,
        "companion_publish_commit" => PUBLICATION_OVERRIDES,
        "profile_editor_save" => PROFILE_EDITOR_SAVE_OVERRIDES,
        "game_background_save" => BACKGROUND_OVERRIDES,
        _ => &[],
    };
    Some(Policy { default, overrides })
}

#[cfg(test)]
#[path = "effect_tests.rs"]
mod tests;
