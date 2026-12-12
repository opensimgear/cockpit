use super::*;
use crate::mcp_tools::ApprovalAction;

#[tokio::test]
async fn reviewed_dirty_drafts_cannot_be_discarded_after_their_window_closes() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let caller: Caller = run.into();
    let client = caller.client_key();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    for (window, action) in [
        ("designer", ApprovalAction::DesignerDiscard),
        ("Profiles", ApprovalAction::ProfileEditorDiscard),
    ] {
        let (prompt, args) = server.tools.missing_editor_review(&client, action);
        let proposal = prompt.proposal.clone();
        server.show_approval_review(caller.clone(), authority.clone(), prompt, false, false).unwrap();
        assert_eq!(server.pending_approval_review().unwrap()["proposalId"], proposal);
        server.decide_approval_review(&proposal, true, None).unwrap();
        assert!(server.pending_approval_review().is_none());
        let outcome = server.tools.call(action.tool(), args.clone(), &client);
        assert_eq!(outcome["error"]["code"], "native_rejected", "{window}: {outcome}");
        assert_eq!(outcome["error"]["message"], format!("The local {window} window is unavailable."));
        assert!(outcome.get("data").is_none());
        assert_eq!(server.tools.call(action.tool(), args, &client), outcome);
    }
    server.shutdown();
}

#[test]
fn publication_review_displays_every_access_change_and_the_observed_host_revision() {
    let unchanged = json!({"saveAsLatest":true,"selection":{"expectedHostToken":"host:87"}});
    assert!(ApprovalAction::for_call("companion_publish_commit", &unchanged).is_none());
    let mut args = unchanged;
    args["selection"]["companionIds"] = json!([]);
    let action = ApprovalAction::for_call("companion_publish_commit", &args).unwrap();
    assert!(matches!(action, ApprovalAction::CompanionPublishSelection));
    assert!(action.is_conditional());
    let mut changes = vec!["Publication sha256:abcd".to_string(), "Replace sha256:previous on screen-a".to_string()];
    changes.extend((0..32).map(|id| format!("Remove access for installation-{id:02}")));
    changes.push("Grant access to screen-b".to_string());
    let (title, approve, deny, text) = approval_dialog::details(action, &changes.join("\n"), "flight\r\n\tpanel", 87);
    assert_eq!(title, "Approve panel access changes?");
    assert_eq!(approve, "Save and change access");
    assert_eq!(deny, "Keep current access");
    assert!(text.contains("Panel selection ID: flight panel"));
    assert!(text.contains("Companion host revision: 87"));
    assert!(text.contains("Affected input sessions will stop"));
    for line in changes {
        assert!(text.contains(&line), "Missing {line}");
    }
}

#[test]
fn desktop_review_distinguishes_the_authority_and_consequences_of_protected_operations() {
    use crate::gateways::ControllerIdentityEdit;
    use crate::mcp_tools::{ApprovalAction::*, BackupAction, IntegrationAction};
    // The operator must be able to tell similar changes apart and decline each.
    for (action, label, consequence) in [
        (ProfileDelete, "Delete profile", "cannot be undone"),
        (ProfileReset, "Reset library", "virtual slot pins"),
        (DriverUtility, "Open utility", "affect device configuration"),
        (DriverInstall, "Continue to Windows", "administrator consent"),
        (RetiredOutputAcknowledge, "Dismiss recovery record", "sends no output"),
        (CompanionPairing, "Pair companion", "companion credential"),
        (CompanionRevocation, "Revoke access", "remove its saved assignments"),
        (CompanionListener, "Apply change", "disconnects active companions"),
        (CompanionAssign, "Assign panel", "access to the panel"),
        (CompanionUnassign, "Remove assignment", "release its active session"),
        (CompanionTakeover, "Transfer assignment", "release the current session"),
        (CompanionPrune, "Remove publications", "unreferenced publications"),
        (CompanionFirmwareFlash, "Install firmware", "Keep the device connected"),
        (CompanionUsbForget, "Clear settings", "Set up its connection again"),
        (CompanionUsbProvision, "Apply settings", "save the connection settings"),
        (GameRemove, "Remove game", "game files stay on disk"),
        (GameLaunch, "Launch game", "replace the current active profile"),
        (GameArtworkReset, "Reset artwork", "default background"),
        (DesktopOutputSettings, "Save settings", "stops an applied profile"),
        (ProcessMonitorEnable, "Allow monitoring", "Windows permission"),
        (GameIntegrationRemove, "Remove integration", "Cockpit-managed integration files"),
        (DiscoveryApply, "Apply changes", "complete MCP discovery batch"),
        (TagDefinitions, "Apply tag changes", "assignments from games"),
        (ActivityClear, "Clear activity", "Newer events stay"),
        (ActivityRetention, "Apply change", "delete events older"),
        (Integration(IntegrationAction::Listener), "Apply change", "disconnects existing MCP clients"),
        (Integration(IntegrationAction::Create), "Create credential", "grants the named client"),
        (Integration(IntegrationAction::Rotate), "Replace token", "ends access for the current token"),
        (Integration(IntegrationAction::Revoke), "Revoke credential", "retires work waiting"),
        (Backup(BackupAction::Remove), "Remove backup", "no longer be available"),
        (Backup(BackupAction::Restore), "Queue restore", "invalidate previous credentials"),
        (StorageRestart, "Restart Cockpit", "apply the queued backup"),
        (HidRecordingDiscard, "Discard recording", "no longer be available to export"),
        (ControllerIdentity(ControllerIdentityEdit::Reassign), "Reassign connection", "retired identity"),
        (ControllerIdentity(ControllerIdentityEdit::Forget), "Forget controller", "Saved profiles"),
        (StandaloneDeviceAction, "Run action", "reviewed command once"),
        (GatewayControllerLifecycle {layout:false}, "Change controller", "game bindings"),
        (GatewayControllerLifecycle {layout:true}, "Apply layout", "reconnect the gateway"),
        (GatewayModuleForget, "Forget module", "connected gateway roster"),
        (GatewayHistoryRemove, "Clean up history", "Independent routes"),
        (DeviceCleanup, "Clean up", "changes already committed"),
        (DeviceHistoryRemove, "Remove history", "live sighting"),
        (UsbConfiguration {reset:true}, "Load defaults", "Apply and save are separate"),
        (UsbConfiguration {reset:false}, "Discard draft", "restore the applied settings"),
        (CanConfiguration {reset:true}, "Load defaults", "Apply and save are separate"),
        (CanConfiguration {reset:false}, "Discard draft", "restore the applied settings"),
    ] {
        let (title, approve, deny, details) = approval_dialog::details(action, "Selected target", "identity", 52);
        assert!(title.ends_with('?'), "{title}");
        assert_eq!(approve, label, "{title}");
        assert!(!deny.is_empty() && deny != approve, "{title}");
        assert!(details.contains("Selected target"), "{title}");
        assert!(details.contains(consequence), "{title}: {details}");
        if details.contains(" ID: identity") {
            assert!(details.contains(": 52\n"), "{title}");
        }
    }
}

#[test]
fn designer_discard_routes_through_conditional_review_with_exact_editor_identity() {
    let action = ApprovalAction::for_call("designer_editor_discard", &json!({})).unwrap();
    assert!(matches!(action, ApprovalAction::DesignerDiscard));
    assert!(action.is_conditional());
    assert_eq!(action.tool(), "designer_editor_discard");
    let session = "32345678-1234-4234-8234-123456789abc";
    for kind in ["Widget editor", "Panel editor"] {
        let (title, approve, deny, description) = approval_dialog::details(action, kind, session, 42);
        assert!(title.contains("discarding the designer draft"));
        assert_eq!(approve, "Discard draft");
        assert_eq!(deny, "Keep draft");
        assert!(description.contains(kind));
        assert!(description.contains(&format!("Designer ID: {session}")));
        assert!(description.contains("Editor revision: 42"));
        assert!(description.contains("unsaved changes"));
        assert!(description.contains("Saved widgets and panels stay in the workspace"));
    }
}

#[test]
fn profile_discard_routes_through_conditional_review_with_exact_editor_identity() {
    let action = ApprovalAction::for_call("profile_editor_discard", &json!({})).unwrap();
    assert!(matches!(action, ApprovalAction::ProfileEditorDiscard));
    assert!(action.is_conditional());
    assert_eq!(action.tool(), "profile_editor_discard");
    let session = "32345678-1234-4234-8234-123456789abc";
    let (title, approve, deny, description) = approval_dialog::details(action, "Profile editor", session, 42);
    assert!(title.contains("discarding the profile draft"));
    assert_eq!(approve, "Discard draft");
    assert_eq!(deny, "Keep draft");
    assert!(description.contains("Profile editor"));
    assert!(description.contains(&format!("Profile editor ID: {session}")));
    assert!(description.contains("Editor revision: 42"));
    assert!(description.contains("unsaved changes"));
}

#[test]
fn profile_discard_requires_canonical_session_and_exact_revision_before_preview() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let caller: Caller = run.into();
    let client = caller.client_key();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    let mut args = json!({
        "sessionId":"32345678-1234-4234-8234-123456789ABC", "expectedEditorRevision":42,
        "operationId":uuid::Uuid::new_v4()
    });
    let rejected = |args: &Value| match server.tools.prepare_conditional_approval(
        &server.manager, &authority, ApprovalAction::ProfileEditorDiscard, args, &client,
    ) {
        Err(error) => error,
        Ok(_) => panic!("Invalid profile editor identity or revision must not reach native preview"),
    };
    assert_eq!(rejected(&args)["error"]["code"], "invalid_arguments");
    args["sessionId"] = json!("32345678-1234-4234-8234-123456789abc");
    args.as_object_mut().unwrap().remove("expectedEditorRevision");
    assert_eq!(rejected(&args)["error"]["code"], "invalid_arguments");
    server.shutdown();
}

#[test]
fn designer_discard_requires_canonical_session_and_exact_revision_before_preview() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let caller: Caller = run.into();
    let client = caller.client_key();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    let mut args = json!({
        "sessionId":"32345678-1234-4234-8234-123456789ABC", "expectedEditorRevision":42,
        "operationId":uuid::Uuid::new_v4()
    });
    let rejected = |args: &Value| match server.tools.prepare_conditional_approval(
        &server.manager, &authority, ApprovalAction::DesignerDiscard, args, &client,
    ) {
        Err(error) => error,
        Ok(_) => panic!("Invalid designer identity or revision must not reach native preview"),
    };
    assert_eq!(rejected(&args)["error"]["code"], "invalid_arguments");
    args["sessionId"] = json!("32345678-1234-4234-8234-123456789abc");
    args.as_object_mut().unwrap().remove("expectedEditorRevision");
    assert_eq!(rejected(&args)["error"]["code"], "invalid_arguments");
    server.shutdown();
}

fn profile_review(server: &Server, caller: &Caller, authority: &McpAuthorization) -> ApprovalPrompt {
    let client = caller.client_key();
    let created = server.tools.call("profile_create", json!({
        "operationId": uuid::Uuid::new_v4(), "name": uuid::Uuid::new_v4()
    }), &client);
    assert_eq!(created["ok"], true, "{created}");
    let document = &created["data"]["document"];
    let (_, review) = server.tools.prepare_approval(
        &server.manager, authority, ApprovalAction::ProfileDelete,
        &json!({
            "id": document["id"],
            "expectedRevision": document["revision"],
            "operationId": uuid::Uuid::new_v4()
        }),
        &client,
    ).unwrap();
    review.unwrap()
}

#[tokio::test]
async fn cancellation_releases_review_and_late_decision_cannot_take_replacement() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let caller: Caller = run.clone().into();
    let client = caller.client_key().into_owned();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    let first = profile_review(&server, &caller, &authority);
    let first_id = first.proposal.clone();
    let operation = first.operation.clone();
    server.show_approval_review(caller.clone(), authority.clone(), first, false, true).unwrap();
    assert_eq!(server.pending_approval_review().unwrap()["proposalId"], first_id);
    assert!(server.pending_approval_review().unwrap()["summary"].as_str().unwrap().contains(super::super::assistant::AUTO_DESTRUCTIVE_NOTE));
    let busy = server.show_approval_review(
        caller.clone(), authority.clone(), profile_review(&server, &caller, &authority), false, false,
    ).unwrap_err();
    assert_eq!(busy["error"]["code"], "approval_busy");

    let args = serde_json::Map::from_iter([("operationId".into(), json!(operation))]);
    let cancelled = server.execute_assistant_tool(&run, "operation_cancel".into(), args).await;
    assert_eq!(cancelled["data"]["state"], "cancelled");
    assert!(server.pending_approval_review().is_none());
    let next = profile_review(&server, &caller, &authority);
    let next_id = next.proposal.clone();
    let target = next.target.clone();
    server.show_approval_review(caller, authority, next, false, false).unwrap();
    assert!(server.decide_approval_review(&first_id, true, None).unwrap_err().contains("no longer pending"));
    assert!(server.decide_approval_review(&next_id, true, Some("fixture".into())).is_err());
    assert_eq!(server.pending_approval_review().unwrap()["proposalId"], next_id);
    server.decide_approval_review(&next_id, true, None).unwrap();
    assert!(server.pending_approval_review().is_none());
    assert_eq!(server.tools.call("profile_get", json!({"id":target}), &client)["ok"], false);
    server.shutdown();
}

#[tokio::test]
async fn expired_or_retired_review_cannot_block_a_live_proposal() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let caller: Caller = run.clone().into();
    let client = caller.client_key();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    let mut expiring = profile_review(&server, &caller, &authority);
    expiring.expires = Instant::now() + Duration::from_millis(5);
    server.show_approval_review(caller.clone(), authority.clone(), expiring, false, false).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while server.pending_approval_review().is_some() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }).await.unwrap();

    let next = profile_review(&server, &caller, &authority);
    let stale = profile_review(&server, &caller, &authority);
    server.show_approval_review(caller.clone(), authority.clone(), next, false, false).unwrap();
    server.retire_assistant_run(&run);
    assert!(server.pending_approval_review().is_none());
    assert!(server.show_approval_review(caller, authority, stale, false, false).is_err());
    server.shutdown();
}

#[test]
fn ledger_cancellation_wins_before_the_renderer_is_notified() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let caller: Caller = run.into();
    let client = caller.client_key().into_owned();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    let review = profile_review(&server, &caller, &authority);
    let proposal = review.proposal.clone();
    let operation = review.operation.clone();
    let target = review.target.clone();
    server.show_approval_review(caller, authority, review, false, false).unwrap();

    // Cancel at the ledger, then deliver a desktop decision before the
    // dispatcher has had a chance to remove the review and notify the renderer.
    let cancelled = server.tools.call("operation_cancel", json!({"operationId":operation}), &client);
    assert_eq!(cancelled["data"]["state"], "cancelled");
    let late = server.decide_approval_review(&proposal, true, None).unwrap_err();
    assert!(late.contains("no longer pending"), "{late}");
    assert!(server.pending_approval_review().is_none());
    assert_eq!(server.tools.call("profile_get", json!({"id":target}), &client)["ok"], true);
    server.shutdown();
}
