use super::*;
use crate::{gateways::GatewayManager, mcp::RunProvider};
use serde_json::json;

#[test]
fn auto_reviews_only_destructive_effects_and_ask_confirms_every_mutation() {
    let args = json!({});
    assert!(PermissionMode::default().requires_confirmation("profile_create", &args));
    assert!(!PermissionMode::Auto.requires_confirmation("profile_create", &args));
    assert!(!PermissionMode::Auto.requires_confirmation("profile_apply", &args));
    assert!(!PermissionMode::Yolo.requires_confirmation("profile_apply", &args));
    assert!(PermissionMode::Ask.requires_confirmation("game_tag_definitions_save", &args));
    for tool in ["profile_save_prepared", "profile_apply", "profile_stop", "ui_preferences_save"] {
        assert!(PermissionMode::Ask.requires_confirmation(tool, &args), "{tool}");
        assert!(!PermissionMode::Auto.requires_confirmation(tool, &args), "{tool}");
        assert!(!PermissionMode::Auto.should_review_for_destruction(tool, &args), "{tool}");
    }
    assert!(PermissionMode::Auto.should_review_for_destruction("profile_delete", &args));
    assert!(PermissionMode::Auto.should_review_for_destruction("game_background_save", &json!({"path":null})));
    assert!(!PermissionMode::Auto.should_review_for_destruction("game_background_save", &json!({"path":"replacement.png"})));
    assert!(!PermissionMode::Ask.should_review_for_destruction("profile_delete", &args));
    assert!(!PermissionMode::Yolo.should_review_for_destruction("profile_delete", &args));
    for mode in [
        PermissionMode::Ask,
        PermissionMode::Auto,
        PermissionMode::Yolo,
    ] {
        assert!(!mode.requires_confirmation("profiles_list", &args));
        // Deleting a profile already gets a native review, so no additional confirmation is shown.
        assert!(!mode.requires_confirmation("profile_delete", &args));
    }
    assert!(serde_json::from_value::<PermissionMode>(json!("bypass")).is_err());
}

#[test]
fn permission_preview_includes_targets_and_revisions_and_omits_secrets() {
    let preview = safe_preview(&json!({
        "name":"New profile\n", "profileId":"profile-1", "expectedRevision":12,
        "operationId":"operation-1", "password":"private", "settings":{"apiKey":"private"}
    }));
    assert!(preview.contains("name = New profile"));
    assert!(preview.contains("profileId = profile-1"));
    assert!(preview.contains("expectedRevision = 12"));
    assert!(!preview.contains("private"));
    assert!(!preview.contains("settings"));
}

#[tokio::test]
async fn decision_is_one_shot_and_retirement_wins_over_late_consent() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server
        .start_assistant_run(RunProvider::ManagedAcp, 1)
        .unwrap();
    let (send, receive) = tokio::sync::oneshot::channel();
    send.send(true).unwrap();
    wait_for_decision(&run, receive).await.unwrap();
    let (send, receive) = tokio::sync::oneshot::channel();
    send.send(false).unwrap();
    assert!(wait_for_decision(&run, receive)
        .await
        .unwrap_err()
        .contains("declined"));
    let (send, receive) = tokio::sync::oneshot::channel();
    server.retire_assistant_run(&run);
    send.send(true).unwrap();
    assert_eq!(
        wait_for_decision(&run, receive).await.unwrap_err(),
        super::super::STOPPED
    );
    server.shutdown();
}

#[tokio::test]
async fn missing_local_window_cannot_grant_permission() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server
        .start_assistant_run(RunProvider::ManagedAcp, 1)
        .unwrap();
    assert!(server
        .confirm_assistant_call(&run, "profile_create", &json!({"name":"test"}), false)
        .await
        .unwrap_err()
        .contains("Cockpit window"));
    server.shutdown();
}
