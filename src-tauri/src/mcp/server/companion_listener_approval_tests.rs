use super::*;

#[test]
fn mcp_listener_settings_use_exact_revisions_and_disable_the_real_listener() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let writer = server
        .create_credential("Listener approval test".into(), "write".into(), 0)
        .unwrap();
    let token = writer["token"].as_str().unwrap();
    let bind = || std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let rpc_socket = bind();
    let rpc_port = rpc_socket.local_addr().unwrap().port();
    drop(rpc_socket);
    server
        .configure(SettingsUpdate {
            enabled: true,
            port: rpc_port,
            expected_settings_revision: 1,
        })
        .unwrap();
    let endpoint = format!("http://127.0.0.1:{rpc_port}/mcp");
    let call = |name, arguments| {
        rpc(
            &endpoint,
            token,
            "tools/call",
            json!({"name":name,"arguments":arguments}),
        )["result"]["structuredContent"]
            .clone()
    };
    let listener = || call("companion_listener_get", json!({}))["data"].clone();
    let initial = listener();
    assert_eq!(initial["configuredEnabled"], false);
    let name = "companion_listener_save";
    let operation = || uuid::Uuid::new_v4().to_string();
    let enable = |revision: &Value, port| {
        json!({"enabled":true,"address":"127.0.0.1","port":port,
        "advertisedHost":"127.0.0.1","discovery":false,"expectedSettingsRevision":revision,"operationId":operation()})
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

    let listener_socket = bind();
    let port = listener_socket.local_addr().unwrap().port();
    drop(listener_socket);
    let cancelled = enable(&initial["settingsRevision"], port);
    let pending = submit(&cancelled);
    assert_eq!(listener(), initial);
    let cancellation = call(
        "operation_cancel",
        json!({"operationId":cancelled["operationId"]}),
    );
    assert_eq!(cancellation["data"]["state"], "cancelled", "{cancellation}");
    resolve(&cancelled, &pending);
    assert_eq!(listener(), initial);

    let enabled = enable(&initial["settingsRevision"], port);
    let pending = submit(&enabled);
    let stale = enable(&initial["settingsRevision"], port);
    let stale_prompt = submit(&stale);
    resolve(&enabled, &pending);
    let receipt = call(name, enabled.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(receipt["data"]["enabled"], true, "{receipt}");
    assert_eq!(call(name, enabled), receipt);
    resolve(&stale, &stale_prompt);
    let outcome = call(
        "operation_status",
        json!({"operationId":stale["operationId"]}),
    );
    assert_eq!(outcome["data"]["state"], "stale", "{outcome}");

    let live = listener();
    let disable = json!({"enabled":false,"expectedSettingsRevision":live["settingsRevision"],"operationId":operation()});
    let pending = submit(&disable);
    assert_eq!(listener(), live);
    resolve(&disable, &pending);
    assert_eq!(call(name, disable)["data"]["configuredEnabled"], false);
    let disabled = listener();
    assert_eq!(disabled["enabled"], false);

    let occupied = bind();
    let blocked = enable(
        &disabled["settingsRevision"],
        occupied.local_addr().unwrap().port(),
    );
    let pending = submit(&blocked);
    resolve(&blocked, &pending);
    let receipt = call(name, blocked);
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(receipt["data"]["configuredEnabled"], true);
    assert_eq!(receipt["data"]["enabled"], false);
    assert!(receipt["data"]["lastError"].is_string(), "{receipt}");
}
