#[test]
fn approved_profile_delete_keeps_its_original_authorization_and_request_identity() {
    let manager = GatewayManager::mcp_test_manager();
    let client = crate::mcp_tools::native_client("approval-delete");
    assert!(manager.mcp_approval_authorization(&client).is_err());
    manager.mcp_authorize_client(&client, true);
    let authorization = manager.mcp_approval_authorization(&client).unwrap();
    let created = manager.request(json!({"command":"profile_create","name":"Approval target","clientId":CLIENT}));
    assert_eq!(created["ok"], true, "{created}");
    let document = &created["state"]["profiles"]["document"];
    let request = json!({"command":"profile_delete","clientId":client,
        "id":document["id"],"expectedRevision":document["revision"]});
    let mut wrong_command = request.clone();
    wrong_command["command"] = json!("profile_create");
    assert_eq!(manager.mcp_approved_profile_delete(wrong_command, Value::Null, authorization.clone())["ok"], false);
    let mut wrong_client = request.clone();
    wrong_client["clientId"] = json!("different-client");
    assert_eq!(manager.mcp_approved_profile_delete(wrong_client, Value::Null, authorization.clone())["ok"], false);
    manager.mcp_authorize_client(&client, false);
    assert!(manager.mcp_approval_authorization(&client).is_err());
    manager.mcp_authorize_client(&client, true);
    let stale = manager.mcp_approved_profile_delete(request.clone(), Value::Null, authorization);
    assert_eq!(stale["ok"], false, "{stale}");
    assert!(stale["error"].as_str().unwrap().contains("authorization"));
    let authorization = manager.mcp_approval_authorization(&client).unwrap();
    assert_eq!(manager.mcp_approved_profile_delete(request.clone(), json!({"invalid":"owner"}), authorization.clone())["ok"], false);
    let mut stale_revision = request.clone();
    stale_revision["expectedRevision"] = json!(0);
    assert_eq!(manager.mcp_approved_profile_delete(stale_revision, Value::Null, authorization.clone())["ok"], false);
    let expired = manager.mcp_approved_profile_delete(
        request.clone(), Value::Null, authorization.clone().valid_until(std::time::Instant::now()),
    );
    assert!(expired["error"].as_str().unwrap().contains("expired"), "{expired}");
    let active = manager.request(json!({"command":"profile_apply","id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1,"clientId":CLIENT}));
    assert_eq!(active["ok"], true, "{active}");
    let changed_owner = manager.mcp_approved_profile_delete(request.clone(), Value::Null, authorization.clone());
    assert_eq!(changed_owner["ok"], false, "{changed_owner}");
    assert_eq!(manager.request(json!({"command":"profile_stop","clientId":CLIENT}))["ok"], true);
    let accepted = manager.mcp_approved_profile_delete(request, Value::Null, authorization);
    assert_eq!(accepted["ok"], true, "{accepted}");
    manager.shutdown();
}
