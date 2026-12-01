use super::*;
const CLIENT: &str = "native-cleanup-review";
fn bind(manager: &GatewayManager, source: &str) -> String {
    let mut profiles = manager.profiles.lock().unwrap();
    let created = profiles
        .request(&json!({"command":"profile_create","name":"Cleanup references"}))
        .unwrap();
    let mut document = created["document"].clone();
    document["resources"] =
        json!([{"id":"control","name":"Panel","kind":"device","required":true,"ports":[]}]);
    let saved = profiles
        .request(&json!({"command":"profile_save","document":document,"expectedRevision":1}))
        .unwrap();
    let id = saved["document"]["id"].as_str().unwrap();
    profiles
        .request(
            &json!({"command":"profile_assignments_save","id":id,"expectedRevision":2,
            "assignments":[{"resourceId":"control","sourceId":source,"ports":[]}]}),
        )
        .unwrap();
    id.into()
}
fn remembered() -> Value {
    json!({"id":"resource:panel","name":"Panel","type":"controller","role":"","presence":"offline",
            "hidden":false,"enabled":null,"owner":null,"capture":"unknown","status":"Disconnected",
            "diagnostics":[],"connections":[],"targets":[],"evidence":["binding-source:panel-source"],"references":[],
            "firstSeen":1,"lastSeen":2,"observedAt":2,"provider":"controllers","stale":true,
            "forget":{"allowed":true,"reason":"","effect":"Local history"}})
}

#[test]
fn cleanup_controller_review_blocks_online_and_referenced_targets_without_removing_identity() {
    let root = crate::test_directory();
    let (manager, offline, online) =
        GatewayManager::mcp_test_manager_with_reassignment(root.path().join("controllers.json"));
    let target = json!({"kind":"controller","sourceId":offline});
    let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
    assert_eq!(review["eligible"], true, "{review}");
    assert!(review["evidence"]["expectedInventoryHash"].is_string());
    assert_eq!(
        manager.device_cleanup_review(&target, CLIENT, None).unwrap(),
        review
    );
    let profile = bind(&manager, &offline);
    let referenced = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
    assert_eq!(referenced["eligible"], false);
    assert_eq!(referenced["profileReferences"], json!([profile]));
    assert_ne!(
        referenced["evidence"]["reviewHash"],
        review["evidence"]["reviewHash"]
    );
    let connected = manager
        .device_cleanup_review(&json!({"kind":"controller","sourceId":online}), CLIENT, None)
        .unwrap();
    assert_eq!(connected["eligible"], false);
    assert!(connected["reason"].as_str().unwrap().contains("Disconnect"));
    assert!(manager
        .controllers
        .request(&json!({"command":"controller_forget_preview","sourceId":offline}))
        .is_ok());
    manager.shutdown();
}

#[test]
fn cleanup_native_module_and_remembered_reviews_use_real_effect_evidence_and_references() {
    let (manager, state, writes) = GatewayManager::mcp_test_manager_with_gateway_module_forget();
    let module = json!({"kind":"gateway-module","gatewayId":"stm32:1234567890abcdefabcdef12",
            "moduleId":"1234567890abcdef1234567890abcdef"});
    assert_eq!(
        manager.device_cleanup_review(&module, CLIENT, None).unwrap()["eligible"],
        true
    );
    state.lock().unwrap()["online"] = json!(true);
    assert_eq!(
        manager.device_cleanup_review(&module, CLIENT, None).unwrap()["eligible"],
        false
    );
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    manager
        .ui_preferences
        .write(
            "remembered",
            0,
            json!({"components":[remembered()],"forgotten":{}}),
        )
        .unwrap();
    let target = json!({"kind":"remembered","id":"resource:panel"});
    let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
    assert_eq!(review["eligible"], true);
    assert_eq!(review["evidence"]["revision"], 1);
    let profile = bind(&manager, "panel-source");
    let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
    assert_eq!(review["eligible"], false);
    assert_eq!(review["profileReferences"], json!([profile]));
    assert_eq!(manager.ui_preferences.read("remembered").unwrap().revision, 1);
    manager.shutdown();
}

#[test]
fn cleanup_companion_review_is_offline_reference_aware_and_credential_free() {
    let (manager, companion) = GatewayManager::mcp_test_manager_with_paired_companion();
    let hub = manager.companion_host.hub().unwrap();
    hub.disconnect_connection("pairing-approval-connection", hub.now_ms());
    let target = json!({"kind":"companion","companionId":companion});
    let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
    assert_eq!(review["eligible"], true, "{review}");
    assert!(review["evidence"]["expectedHostToken"].is_string());
    assert!(!review.to_string().contains("credential"));
    let profile = bind(&manager, &companion);
    let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
    assert_eq!(review["eligible"], false);
    assert_eq!(review["profileReferences"], json!([profile]));
    let sources = manager
        .profile_resources
        .companion_cleanup_source_ids(&companion, &["assigned-panel"])
        .unwrap();
    assert!(sources.contains(&"assigned-panel".into()));
    assert!(sources.contains(&format!("companion-instance:assigned-panel")));
    manager.shutdown();
}

#[test]
fn cleanup_review_bounds_aggregate_output_and_rejects_malformed_or_unauthorized_targets() {
    let target = json!({"kind":"remembered","id":"gateway:one"});
    let review = reviewed(
        &target,
        "Local history",
        vec![],
        json!({"revision":4,"removedIds":["gateway:one","module:one"],"retainedIds":["resource:two"]}),
        None,
    )
    .unwrap();
    assert_eq!(review["evidence"]["removedCount"], 2);
    assert_eq!(review["evidence"]["retainedCount"], 1);
    assert!(review["evidence"].get("removedIds").is_none());
    let manager = GatewayManager::mcp_test_manager();
    for target in [
        json!({"kind":"unknown"}),
        json!({"kind":"controller","sourceId":"one","extra":true}),
        json!({"kind":"companion","companionId":"bad.id"}),
        json!({"kind":"remembered","id":""}),
    ] {
        assert!(manager.device_cleanup_review(&target, CLIENT, None).is_err());
    }
    assert!(manager
        .device_cleanup_review(&json!({"kind":"controller","sourceId":"one"}), "bad", None)
        .is_err());
    assert_eq!(cleanup_references(&json!(["b", "a", "b"])), vec!["a", "b"]);
    manager.shutdown();
}
