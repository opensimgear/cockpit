use super::*;

#[test]
fn mcp_retired_output_acknowledgement_waits_for_approval_and_preserves_cancelled_records() {
    let (manager, reference) = GatewayManager::mcp_test_manager_with_retired_output();
    let server = Server::open(Arc::new(manager), None);
    let writer = server.create_credential("Output recovery test".into(), "write".into(), 0).unwrap();
    let token = writer["token"].as_str().unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 1 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))
        ["result"]["structuredContent"].clone();
    let status = || call("profile_retired_recovery_status", json!({}))["data"].clone();
    let request = || json!({"reference":reference,"operationId":uuid::Uuid::new_v4().to_string()});
    let name = "profile_retired_recovery_acknowledge";
    let submit = |args: &Value| {
        let pending = call(name, args.clone());
        assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
        assert_eq!(call(name, args.clone()), pending);
        pending
    };
    let resolve = |args: &Value, pending: &Value| {
        let generation = server.state.lock().unwrap().generation;
        let principal = server.authenticate(token, generation).unwrap();
        let native = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authority = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(principal, authority, args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(), true);
    };

    let before = status();
    assert!(before["outputs"].as_array().unwrap().iter().any(|output| output["reference"] == reference));
    let cancelled = request();
    let pending = submit(&cancelled);
    assert_eq!(status(), before);
    let mut changed = cancelled.clone();
    changed["reference"]["owner"]["generation"] = json!("99999999");
    assert_eq!(call(name, changed)["error"]["code"], "operation_conflict");
    let mut forged = cancelled.clone();
    forged["confirmed"] = json!(true);
    assert_eq!(call(name, forged)["error"]["code"], "invalid_arguments");
    let cancellation = call("operation_cancel", json!({"operationId":cancelled["operationId"]}));
    assert_eq!(cancellation["data"]["state"], "cancelled", "{cancellation}");
    resolve(&cancelled, &pending);
    assert_eq!(status(), before);

    let approved = request();
    let pending = submit(&approved);
    let stale = request();
    let stale_proposal = submit(&stale);
    resolve(&approved, &pending);
    let receipt = call(name, approved.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(call(name, approved.clone()), receipt);
    let outcome = call("operation_status", json!({"operationId":approved["operationId"]}));
    assert_eq!(outcome["data"]["state"], "completed", "{outcome}");
    assert_eq!(status()["outputs"], json!([]));
    resolve(&stale, &stale_proposal);
    let outcome = call("operation_status", json!({"operationId":stale["operationId"]}));
    assert_eq!(outcome["data"]["state"], "stale", "{outcome}");
    assert_eq!(status()["outputs"], json!([]));

    let audit = server.manager.test_activity_events(&["mcp_approval_completed", "mcp_approval_cancelled", "mcp_approval_stale"]);
    assert_eq!(audit.as_array().unwrap().len(), 3, "{audit}");
    let audit = audit.to_string();
    assert!(!audit.contains(reference["recordHash"].as_str().unwrap()));
    assert!(!audit.contains(reference["owner"]["session"].as_str().unwrap()));
}
