use super::*;

#[test]
fn mcp_companion_pairing_requires_a_live_trusted_decision_for_the_exact_request() {
    let (manager, request_id, companion_id) =
        GatewayManager::mcp_test_manager_with_pending_companion();
    let server = Server::open(Arc::new(manager), None);
    let writer = server
        .create_credential("Pairing test".into(), "write".into(), 0)
        .unwrap();
    let token = writer["token"].as_str().unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    server
        .configure(SettingsUpdate {
            enabled: true,
            port,
            expected_settings_revision: 1,
        })
        .unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| {
        rpc(
            &endpoint,
            token,
            "tools/call",
            json!({"name":name,"arguments":arguments}),
        )["result"]["structuredContent"]
            .clone()
    };
    let inventory = || call("companion_inventory", json!({}))["data"]["host"].clone();
    let request = || json!({"requestId":request_id,"companionId":companion_id,"operationId":uuid::Uuid::new_v4().to_string()});
    let submit = |args: &Value| {
        let pending = call("companion_approve", args.clone());
        assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
        assert_eq!(call("companion_approve", args.clone()), pending);
        pending
    };
    let resolve = |args: &Value, pending: &Value| {
        let generation = server.state.lock().unwrap().generation;
        let principal = server.authenticate(token, generation).unwrap();
        let native = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authority = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(
            principal,
            authority,
            args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(),
            true,
        );
    };

    assert_eq!(inventory()["clients"], json!([]));
    assert_eq!(inventory()["pending"][0]["requestId"], request_id);
    let cancelled = request();
    let pending = submit(&cancelled);
    let mut changed = cancelled.clone();
    changed["companionId"] = json!("other-installation");
    assert_eq!(
        call("companion_approve", changed)["error"]["code"],
        "operation_conflict"
    );
    let cancellation = call(
        "operation_cancel",
        json!({"operationId":cancelled["operationId"]}),
    );
    assert_eq!(cancellation["data"]["state"], "cancelled", "{cancellation}");
    resolve(&cancelled, &pending);
    assert_eq!(inventory()["clients"], json!([]));

    let approved = request();
    let pending = submit(&approved);
    let superseded = request();
    let superseded_proposal = submit(&superseded);
    resolve(&approved, &pending);
    let receipt = call("companion_approve", approved.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(call("companion_approve", approved), receipt);
    assert!(!receipt.to_string().contains(r#""token":"#));
    assert!(!receipt.to_string().contains(r#""secret":"#));
    let clients = inventory()["clients"].as_array().unwrap().clone();
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0]["companionId"], companion_id);
    resolve(&superseded, &superseded_proposal);
    let outcome = call(
        "operation_status",
        json!({"operationId":superseded["operationId"]}),
    );
    assert_eq!(outcome["data"]["state"], "stale", "{outcome}");
    assert_eq!(inventory()["clients"].as_array().unwrap(), &clients);

    let audit = server.manager.test_activity_events(&[
        "mcp_approval_completed",
        "mcp_approval_cancelled",
        "mcp_approval_stale",
    ]);
    assert_eq!(audit.as_array().unwrap().len(), 3);
    assert!(!audit.to_string().contains(&request_id));
    assert!(!audit.to_string().contains(&companion_id));
}
