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
