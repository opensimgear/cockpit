use super::*;

const CLIENT: &str = "native-batch-execution-fixture";

fn authority(manager: &GatewayManager) -> McpAuthorization {
    manager.mcp_authorize_client(CLIENT, true);
    manager.mcp_approval_authorization(CLIENT).unwrap()
}

fn review(manager: &GatewayManager, target: &Value, authority: &McpAuthorization) -> Value {
    let mut entry = manager
        .device_cleanup_review(target, CLIENT, Some(authority))
        .unwrap();
    assert_eq!(entry["eligible"], true, "{entry}");
    entry["target"] = target.clone();
    entry
}

#[test]
fn approved_batch_controller_removal_fences_the_original_authorization() {
    let root = crate::test_directory();
    let (manager, offline, _) =
        GatewayManager::mcp_test_manager_with_reassignment(root.path().join("controllers.json"));
    let manager = Arc::new(manager);
    let original = authority(&manager);
    let target = json!({"kind":"controller","sourceId":offline});
    let entry = review(&manager, &target, &original);
    let mut context = CleanupExecution::default();
    manager.mcp_authorize_client(CLIENT, false);
    assert_eq!(
        manager.mcp_approved_device_cleanup_target(
            &entry,
            &Value::Null,
            CLIENT,
            original,
            &mut context
        )["ok"],
        false
    );
    let current = authority(&manager);
    let response = manager.mcp_approved_device_cleanup_target(
        &entry,
        &Value::Null,
        CLIENT,
        current.clone(),
        &mut context,
    );
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(
        manager
            .device_cleanup_review(&target, CLIENT, Some(&current))
            .unwrap()["eligible"],
        false
    );
    manager.shutdown();
}

#[test]
fn approved_batch_can_module_removal_skips_reconnected_targets() {
    let (manager, roster, writes) = GatewayManager::mcp_test_manager_with_gateway_module_forget();
    let manager = Arc::new(manager);
    let authority = authority(&manager);
    let target = json!({"kind":"gateway-module","gatewayId":"stm32:1234567890abcdefabcdef12",
        "moduleId":"1234567890abcdef1234567890abcdef"});
    let entry = review(&manager, &target, &authority);
    let mut context = CleanupExecution::default();
    roster.lock().unwrap()["online"] = json!(true);
    let response = manager.mcp_approved_device_cleanup_target(
        &entry,
        &Value::Null,
        CLIENT,
        authority.clone(),
        &mut context,
    );
    assert_eq!(response["ok"], false, "{response}");
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    roster.lock().unwrap()["online"] = json!(false);
    let entry = review(&manager, &target, &authority);
    let response = manager.mcp_approved_device_cleanup_target(
        &entry,
        &Value::Null,
        CLIENT,
        authority,
        &mut context,
    );
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    manager.shutdown();
}

#[test]
fn approved_batch_can_modules_advance_only_through_their_verified_roster_removals() {
    const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
    for intervening_change in ["none", "configuration", "gateway-session"] {
        let (manager, roster, writes) =
            GatewayManager::mcp_test_manager_with_gateway_module_forget_batch();
        let manager = Arc::new(manager);
        let authority = authority(&manager);
        let target =
            |module_id| json!({"kind":"gateway-module","gatewayId":GATEWAY,"moduleId":module_id});
        let first = target("1234567890abcdef1234567890abcdef");
        let second = target("2234567890abcdef1234567890abcdef");
        let first_review = review(&manager, &first, &authority);
        let second_review = review(&manager, &second, &authority);
        assert_eq!(
            first_review["evidence"]["batchRoster"],
            second_review["evidence"]["batchRoster"]
        );
        let mut context = CleanupExecution::default();
        let remove = |entry, context: &mut CleanupExecution| {
            manager.mcp_approved_device_cleanup_target(
                entry,
                &Value::Null,
                CLIENT,
                authority.clone(),
                context,
            )
        };
        let response = remove(&first_review, &mut context);
        assert_eq!(response["ok"], true, "{response}");
        match intervening_change {
            "configuration" => roster.lock().unwrap()["second"]["config"] = json!("new-draft"),
            "gateway-session" => manager.mcp_test_replace_gateway_module_forget_session(GATEWAY),
            _ => {}
        }
        let response = remove(&second_review, &mut context);
        assert_eq!(response["ok"], intervening_change == "none", "{response}");
        assert_eq!(
            writes.load(Ordering::SeqCst),
            if intervening_change == "none" { 2 } else { 1 }
        );
        manager.shutdown();
    }
}

#[test]
fn approved_batch_companion_removal_revokes_only_the_offline_installation() {
    let (manager, companion) = GatewayManager::mcp_test_manager_with_paired_companion();
    let manager = Arc::new(manager);
    let authority = authority(&manager);
    let hub = manager.companion_host.hub().unwrap();
    hub.disconnect_connection("pairing-approval-connection", hub.now_ms());
    let target = json!({"kind":"companion","companionId":companion});
    let entry = review(&manager, &target, &authority);
    let mut context = CleanupExecution::default();
    let response = manager.mcp_approved_device_cleanup_target(
        &entry,
        &Value::Null,
        CLIENT,
        authority.clone(),
        &mut context,
    );
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(
        manager
            .device_cleanup_review(&target, CLIENT, Some(&authority))
            .unwrap()["eligible"],
        false
    );
    manager.shutdown();
}

fn pair_offline_companion(manager: &GatewayManager, id: &str, authority: &McpAuthorization) {
    let hub = manager.companion_host.hub().unwrap();
    let connection = format!("{id}-connection");
    let offer = hub
        .command(&json!({"command":"companion_pair_offer","kind":"desktop","autoApprove":false}))
        .unwrap();
    let pending = hub.handle_wire(
        json!({"type":"pair","version":1,"secret":offer["secret"],"companionId":id,"name":id}),
        &connection,
        hub.now_ms(),
    );
    assert_eq!(pending["type"], "pair-pending");
    let plan = manager
        .mcp_companion_pairing_preview(pending["requestId"].as_str().unwrap(), id, authority)
        .unwrap();
    let paired = manager.mcp_approved_companion_pairing(plan, authority.clone());
    assert_eq!(paired["ok"], true);
    hub.disconnect_connection(&connection, hub.now_ms());
}

#[test]
fn approved_batch_companions_advance_only_through_their_verified_native_removals() {
    for intervening_change in [false, true] {
        let (manager, first) = GatewayManager::mcp_test_manager_with_paired_companion();
        let manager = Arc::new(manager);
        let authority = authority(&manager);
        let hub = manager.companion_host.hub().unwrap();
        hub.disconnect_connection("pairing-approval-connection", hub.now_ms());
        let second = "second-cleanup-panel";
        pair_offline_companion(&manager, second, &authority);
        let first = json!({"kind":"companion","companionId":first});
        let second = json!({"kind":"companion","companionId":second});
        let first_review = review(&manager, &first, &authority);
        let second_review = review(&manager, &second, &authority);
        assert_eq!(
            first_review["evidence"]["expectedHostToken"],
            second_review["evidence"]["expectedHostToken"]
        );
        let mut context = CleanupExecution::default();
        let remove = |entry, context: &mut CleanupExecution| {
            manager.mcp_approved_device_cleanup_target(
                entry,
                &Value::Null,
                CLIENT,
                authority.clone(),
                context,
            )
        };
        let removed = remove(&first_review, &mut context);
        assert_eq!(removed["ok"], true, "{removed}");
        if intervening_change {
            pair_offline_companion(&manager, "unrelated-panel", &authority);
        }
        let next = remove(&second_review, &mut context);
        assert_eq!(next["ok"], !intervening_change, "{next}");
        assert_eq!(
            manager
                .device_cleanup_review(&second, CLIENT, Some(&authority))
                .unwrap()["eligible"],
            intervening_change
        );
        manager.shutdown();
    }
}
