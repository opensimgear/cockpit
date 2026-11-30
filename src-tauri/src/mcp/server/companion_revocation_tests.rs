use super::*;

#[test]
fn mcp_companion_revocation_preserves_cancelled_and_stale_installations() {
    let (manager, companion_id) = GatewayManager::mcp_test_manager_with_paired_companion();
    let server = Server::open(Arc::new(manager), None);
    let writer = server
        .create_credential("Revocation test".into(), "write".into(), 0)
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
    let name = "companion_revoke";
    let before = inventory();
    assert_eq!(before["clients"][0]["companionId"], companion_id);
    let request = || {
        json!({"companionId":companion_id,"expectedHostToken":before["snapshotToken"],
        "operationId":uuid::Uuid::new_v4().to_string()})
    };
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
        server.resolve_approval(
            principal,
            authority,
            args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(),
            true,
        );
    };

    let mut outdated = request();
    outdated["expectedHostToken"] = json!("outdated:0");
    let rejected = call(name, outdated);
    assert_eq!(rejected["error"]["code"], "revision_conflict", "{rejected}");
    let cancelled = request();
    let pending = submit(&cancelled);
    let mut changed = cancelled.clone();
    changed["companionId"] = json!("other-companion");
    assert_eq!(call(name, changed)["error"]["code"], "operation_conflict");
    let cancellation = call(
        "operation_cancel",
        json!({"operationId":cancelled["operationId"]}),
    );
    assert_eq!(cancellation["data"]["state"], "cancelled", "{cancellation}");
    resolve(&cancelled, &pending);
    assert_eq!(inventory(), before);

    let approved = request();
    let pending = submit(&approved);
    let stale = request();
    let stale_proposal = submit(&stale);
    resolve(&approved, &pending);
    let receipt = call(name, approved.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(call(name, approved), receipt);
    assert_eq!(inventory()["clients"], json!([]));
    resolve(&stale, &stale_proposal);
    let outcome = call(
        "operation_status",
        json!({"operationId":stale["operationId"]}),
    );
    assert_eq!(outcome["data"]["state"], "stale", "{outcome}");
    assert_eq!(inventory()["clients"], json!([]));

    let audit = server.manager.test_activity_events(&[
        "mcp_approval_completed",
        "mcp_approval_cancelled",
        "mcp_approval_stale",
    ]);
    assert_eq!(audit.as_array().unwrap().len(), 3, "{audit}");
    assert!(!audit.to_string().contains(&companion_id));
}
