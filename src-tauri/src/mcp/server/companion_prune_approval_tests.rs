use super::*;

#[test]
fn companion_prune_waits_for_exact_desktop_approval_and_replays_its_receipt() {
    let (manager, hub, hash) = GatewayManager::mcp_test_manager_with_companion_prune();
    let server = Server::open(Arc::new(manager), None);
    let credential = server.create_credential("Prune operator".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 1 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, args| rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":args}))
        ["result"]["structuredContent"].clone();
    let inventory = || call("companion_inventory", json!({}))["data"]["host"].clone();
    let submit = |args: &Value| {
        let pending = call("companion_prune", args.clone());
        assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
        assert_eq!(call("companion_prune", args.clone()), pending);
        pending
    };
    let resolve = |args: &Value, pending: &Value| {
        let generation = server.state.lock().unwrap().generation;
        let principal = server.authenticate(token, generation).unwrap();
        let client = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authority = server.manager.mcp_approval_authorization(&client).unwrap();
        server.resolve_approval(
            principal, authority, args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(), true,
        );
    };
    let arguments = |token: &Value| json!({
        "panelIds":["toggle-native-fixture"],"hashes":[],"expectedHostToken":token,
        "operationId":uuid::Uuid::new_v4().to_string(),
    });
    let operation = |args: &Value| json!({"operationId":args["operationId"]});
    let before = inventory();
    assert_eq!(before["publications"][0]["publicationHash"], hash);
    let direct = server.manager.mcp_request(json!({
        "command":"companion_prune","clientId":"prune-native-bypass-test",
        "companion":arguments(&before["snapshotToken"]),
    }));
    assert!(direct["error"].as_str().unwrap().contains("desktop approval"));
    let bad_token = call("companion_prune", arguments(&json!("stale:0")));
    assert_eq!(bad_token["error"]["code"], "revision_conflict", "{bad_token}");

    let cancelled = arguments(&before["snapshotToken"]);
    let pending = submit(&cancelled);
    let mut altered = cancelled.clone();
    altered["hashes"] = json!([hash]);
    assert_eq!(call("companion_prune", altered)["error"]["code"], "operation_conflict");
    let cancellation = call("operation_cancel", operation(&cancelled));
    assert_eq!(cancellation["data"]["state"], "cancelled");
    resolve(&cancelled, &pending);
    assert_eq!(inventory(), before);

    let stale = arguments(&before["snapshotToken"]);
    let pending = submit(&stale);
    hub.mark_saved(&hash).unwrap();
    let current = inventory();
    assert_ne!(current["snapshotToken"], before["snapshotToken"]);
    resolve(&stale, &pending);
    let status = call("operation_status", operation(&stale));
    assert_eq!(status["data"]["state"], "stale", "{status}");
    assert_eq!(inventory(), current);

    let approved = arguments(&current["snapshotToken"]);
    let pending = submit(&approved);
    resolve(&approved, &pending);
    let receipt = call("companion_prune", approved.clone());
    assert_eq!(receipt["data"]["companionPrune"]["removed"], 1, "{receipt}");
    assert_eq!(receipt["data"]["host"]["publications"], json!([]));
    assert_eq!(call("companion_prune", approved), receipt);
    assert!(hub.saved_heads().is_empty());
}
