use super::{policy, Effect};
use serde_json::json;

#[test]
fn protected_access_decisions_always_keep_desktop_review() {
    use crate::mcp_tools::ApprovalAction;
    for name in [
        "mcp_settings_update", "mcp_credential_create", "mcp_credential_rotate",
        "mcp_credential_revoke", "companion_listener_save", "companion_approve",
        "companion_revoke", "companion_assign", "companion_unassign", "companion_takeover",
        "companion_usb_provision", "companion_usb_forget", "game_process_monitor_enable",
        "local_settings_save",
    ] {
        let args = json!({"scope":"desktop"});
        let action = ApprovalAction::for_call(name, &args).unwrap();
        assert!(!action.permits_automatic_approval(&args), "{name}");
    }
    for tool in ["companion_unassign", "companion_usb_forget", "devices_cleanup_apply"] {
        assert!(crate::mcp_tools::assistant_destructive_action(tool, &json!({})), "{tool}");
    }
    let reset = json!({"action":"reset"});
    let action = ApprovalAction::for_call("usb_module_config_change", &reset).unwrap();
    assert!(action.permits_automatic_approval(&reset));
}

#[test]
fn native_policy_resolves_arguments_for_shared_tools() {
    use Effect::*;

    for tool in ["gateway_config_change", "usb_module_config_change"] {
        let policy = policy(tool).unwrap();
        assert_eq!(policy.resolve(&json!({"action":"apply_save"})), LiveDevice);
        assert_eq!(policy.resolve(&json!({"action":"reset"})), Destructive);
        assert_eq!(policy.resolve(&json!({"action":"discard"})), Destructive);
    }

    let local = policy("local_settings_save").unwrap();
    for scope in ["selection-mode", "game-rule", "game-preference"] {
        assert_eq!(local.resolve(&json!({"scope":scope})), Automatic);
    }
    assert_eq!(local.resolve(&json!({"scope":"desktop"})), Access);
    assert_eq!(
        local.resolve(&json!({"scope":"game-provider"})),
        Configuration
    );

    let publication = policy("companion_publish_commit").unwrap();
    assert_eq!(
        publication.resolve(&json!({"saveAsLatest":false})),
        Configuration
    );
    assert_eq!(
        publication.resolve(&json!({"saveAsLatest":true})),
        LiveDevice
    );

    let background = policy("game_background_save").unwrap();
    assert_eq!(background.resolve(&json!({"path":null})), Destructive);
    assert_eq!(background.resolve(&json!({})), Filesystem);

    let profile_save = policy("profile_editor_save").unwrap();
    assert_eq!(profile_save.resolve(&json!({"apply":"save-only"})), Configuration);
    assert_eq!(profile_save.resolve(&json!({"apply":"replace-own-active"})), LiveDevice);
}

#[test]
fn tool_effects_are_independent_of_write_scope_and_caller_confirmation() {
    use Effect::*;

    for (tool, expected) in [
        ("companion_certificate_get", Read),
        ("profile_status", Read),
        ("desktop_autostart_get", Read),
        ("desktop_autostart_set", Configuration),
        ("profile_import", Configuration),
        ("workspace_client_renew", Configuration),
        ("designer_editor_prepare_save", Configuration),
        ("designer_editor_save", LiveDevice),
        ("profile_stop", LiveDevice),
        ("companion_usb_scan", LiveDevice),
        ("companion_usb_update_prepare", LiveDevice),
        ("game_integration_setup", Filesystem),
        ("storage_restore", Destructive),
        ("mcp_credential_rotate", Access),
    ] {
        let policy = policy(tool).unwrap();
        assert_eq!(policy.resolve(&json!({})), expected, "{tool}");
        assert_eq!(
            policy.resolve(&json!({"confirmed":true})),
            expected,
            "{tool}"
        );
    }
    assert!(crate::mcp_tools::is_mutation("companion_certificate_get"));
}
