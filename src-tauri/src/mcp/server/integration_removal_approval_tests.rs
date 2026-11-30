use super::*;

#[test]
fn mcp_integration_removal_rejects_stale_settings_and_dispatches_trusted_approval() {
    let directory = crate::test_directory();
    let catalogue = directory.path().join("Resources/plugins");
    std::fs::create_dir_all(&catalogue).unwrap();
    std::fs::write(
        catalogue.join("DataRefs.txt"),
        "2 1110 Wed Jun 24 15:46:43 2026\n\nsim/flightmodel/position/indicated_airspeed float y knots Fixture speed\n",
    ).unwrap();
    let executable = directory.path().join("X-Plane.exe");
    std::fs::write(&executable, b"MZ").unwrap();
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let writer = server.create_credential("Integration removal test".into(), "write".into(), 0).unwrap();
    let token = writer["token"].as_str().unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 1 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))
        ["result"]["structuredContent"].clone();
    let operation_id = || uuid::Uuid::new_v4().to_string();
    let added = call("game_add", json!({"name":"X-Plane 11 fixture","installPath":directory.path(),
        "executable":executable,"operationId":operation_id()}));
    let id = &added["data"]["gameId"];
    assert_eq!(id, "x-plane-11", "{added}");
    let setup = |port| {
        let saved = server.manager.request(json!({"command":"game_integration_setup",
            "clientId":"desktop-removal-test","gameId":id,"connection":{"port":port}}));
        assert_eq!(saved["ok"], true, "{saved}");
    };
    let integration = || {
        let response = server.manager.request(json!({"command":"game_get_state","clientId":"desktop-removal-test"}));
        response["state"]["games"]["catalogue"].as_array().unwrap().iter()
            .find(|row| row["id"] == *id).unwrap()["integrationSetup"].clone()
    };
    let request = || json!({"gameId":id,"operationId":operation_id()});
    let submit = |args: &Value| {
        let pending = call("game_integration_remove", args.clone());
        assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
        assert_eq!(call("game_integration_remove", args.clone()), pending);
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

    setup(49_000);
    let stale = request();
    let pending = submit(&stale);
    setup(49_001);
    let before = integration();
    assert_eq!(before["removable"], true);
    resolve(&stale, &pending);
    let status = call("operation_status", json!({"operationId":stale["operationId"]}));
    assert_eq!(status["data"]["state"], "stale", "{status}");
    assert_eq!(integration(), before);

    let current = request();
    let pending = submit(&current);
    resolve(&current, &pending);
    let receipt = call("game_integration_remove", current.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(receipt["data"], json!({"gameId":id,"state":"completed","jobId":null}));
    assert_eq!(call("game_integration_remove", current), receipt);
    assert_eq!(integration()["removable"], false);
    assert!(executable.is_file());
}
