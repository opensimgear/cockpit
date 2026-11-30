use super::*;

#[test]
fn activity_clear_requires_approval_and_preserves_later_events() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server.create_credential("Activity editor".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { expected_settings_revision: 1, enabled: true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| {
        rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))
            ["result"]["structuredContent"].clone()
    };
    let operation = || uuid::Uuid::new_v4().to_string();
    let create = |name| {
        let receipt = call("profile_create", json!({"name":name,"operationId":operation()}));
        assert_eq!(receipt["ok"], true, "{receipt}");
    };
    let list = |name| call("activity_list", json!({"search":name}))["data"]["total"].as_u64().unwrap();
    create("beforeclear");
    assert!(list("beforeclear") > 0);
    let args = json!({"operationId":operation()});
    let pending = call("activity_clear", args.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(call("activity_clear", args.clone()), pending);
    assert!(list("beforeclear") > 0);
    create("afterclear");
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let client = mcp_tools::native_client(&format!("mcp-{}", principal.id));
    let authority = server.manager.mcp_approval_authorization(&client).unwrap();
    let generic = server.manager.request(json!({"command":"activity_clear","clientId":client}));
    assert_eq!(generic["ok"], false, "{generic}");
    server.resolve_approval(principal, authority, args["operationId"].as_str().unwrap(),
        pending["data"]["proposalId"].as_str().unwrap(), true);
    let receipt = call("activity_clear", args.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert!(receipt["data"].as_u64().unwrap() > 0, "{receipt}");
    assert_eq!(call("activity_clear", args), receipt);
    assert_eq!(list("beforeclear"), 0);
    assert!(list("afterclear") > 0);
    let events = server.manager.test_activity_events(&[
        "mcp_approval_proposed", "mcp_approval_approved", "mcp_approval_completed",
    ]);
    assert_eq!(events.as_array().unwrap().len(), 3, "{events}");
}

#[test]
fn shorter_activity_retention_requires_approval_bound_to_the_saved_revision() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server.create_credential("Retention editor".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { expected_settings_revision: 1, enabled: true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| {
        rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))
            ["result"]["structuredContent"].clone()
    };
    let args = |days| json!({"retentionDays":days,"operationId":uuid::Uuid::new_v4().to_string()});
    let current = || call("activity_settings_get", json!({}))["data"]["retentionDays"].clone();
    let submit = |args: &Value| call("activity_settings_save", args.clone());
    let extension = args(30);
    let extended = submit(&extension);
    assert_eq!(extended["data"]["retentionDays"], 30);
    assert_eq!(submit(&extension), extended);
    assert_eq!(submit(&args(30))["data"]["retentionDays"], 30);

    let initial = args(14);
    let pending = submit(&initial);
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(current(), 30);
    assert_eq!(submit(&initial), pending);
    let mut changed = initial.clone();
    changed["retentionDays"] = json!(13);
    assert_eq!(submit(&changed)["error"]["code"], "operation_conflict");
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let client = mcp_tools::native_client(&format!("mcp-{}", principal.id));
    let authority = server.manager.mcp_approval_authorization(&client).unwrap();
    let generic = server.manager.mcp_request(json!({"command":"activity_settings_save",
        "clientId":"unregistered-mcp-test-client","retentionDays":14}));
    assert_eq!(generic["ok"], false, "{generic}");
    let tracked = server.manager.request(json!({"command":"activity_settings_save",
        "clientId":client,"retentionDays":14}));
    assert_eq!(tracked["ok"], false, "{tracked}");
    assert_eq!(current(), 30);

    for days in [60, 30] {
        let ui = server.manager.request(json!({"command":"activity_settings_save","retentionDays":days,
            "clientId":"desktop-retention-fixture"}));
        assert_eq!(ui["ok"], true, "{ui}");
    }
    let resolve = |args: &Value, pending: &Value| {
        server.resolve_approval(principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(), true);
    };
    resolve(&initial, &pending);
    let stale = call("operation_status", json!({"operationId":initial["operationId"]}));
    assert_eq!(stale["data"]["state"], "stale", "{stale}");
    assert_eq!(current(), 30);
    let next = args(14);
    let pending = submit(&next);
    assert_eq!(pending["data"]["state"], "awaiting-approval");
    resolve(&next, &pending);
    let completed = submit(&next);
    assert_eq!(completed["data"]["retentionDays"], 14, "{completed}");
    assert_eq!(submit(&next), completed);
    assert_eq!(current(), 14);
    let events = server.manager.test_activity_events(&["mcp_approval_stale", "mcp_approval_completed"]);
    let events = events.as_array().unwrap();
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|event| event["entityId"] == "activity-retention"));
}
