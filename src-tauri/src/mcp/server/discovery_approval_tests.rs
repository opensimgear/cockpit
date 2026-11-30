use super::*;

#[test]
fn discovery_apply_requires_approval_for_destructive_selections() {
    let directory = crate::test_directory();
    let installation = directory.path().join("Discovery Simulator");
    std::fs::create_dir(&installation).unwrap();
    let executable = installation.join("Simulator.exe");
    std::fs::write(&executable, b"MZ").unwrap();
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server.create_credential("Discovery editor".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { expected_settings_revision: 1, enabled: true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))["result"]["structuredContent"].clone();
    let new_operation = || uuid::Uuid::new_v4().to_string();
    let added = call("game_add", json!({"name":"Discovery simulator","installPath":installation,"executable":executable,"operationId":new_operation()}));
    assert_eq!(added["ok"], true, "{added}");
    let game = &added["data"]["gameId"];
    std::fs::remove_file(&executable).unwrap();
    std::fs::remove_dir(&installation).unwrap();

    let prepare = || {
        let review = server.manager.stage_mcp_test_discovery(vec![]);
        let removal = review["entries"].as_array().unwrap().iter().find(|entry| entry["action"] == "remove" && entry["gameId"] == *game).expect("missing fixture removal");
        json!({"scanId":review["scanId"],"actions":[{"id":removal["id"],"selected":true}],"operationId":new_operation()})
    };
    let original = prepare();
    let proposal = call("game_discovery_apply", original.clone());
    assert_eq!(proposal["data"]["state"], "awaiting-approval", "{proposal}");
    assert_eq!(call("game_discovery_apply", original.clone()), proposal);
    let mut forged = original.clone();
    forged["expectedPlan"] = json!("0".repeat(64));
    assert_eq!(call("game_discovery_apply", forged)["error"]["code"], "invalid_arguments");
    let before = call("games_list", json!({}));
    assert!(before["data"]["catalogue"].as_array().unwrap().iter().any(|record| record["id"] == *game));
    let mut changed = original.clone();
    changed["actions"][0]["selected"] = json!(false);
    assert_eq!(call("game_discovery_apply", changed)["error"]["code"], "operation_conflict");

    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&format!("mcp-{}", principal.id))).unwrap();
    let current = prepare();
    server.resolve_approval(principal.clone(), authority.clone(), original["operationId"].as_str().unwrap(), proposal["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("operation_status", json!({"operationId":original["operationId"]}))["data"]["state"], "stale");
    let proposal = call("game_discovery_apply", current.clone());
    assert_eq!(proposal["data"]["state"], "awaiting-approval", "{proposal}");
    server.resolve_approval(principal, authority, current["operationId"].as_str().unwrap(), proposal["data"]["proposalId"].as_str().unwrap(), true);
    let result = call("game_discovery_apply", current.clone());
    assert_eq!(result["data"]["status"], "applied", "{result}");
    assert_eq!(result["data"]["scanId"], current["scanId"]);
    assert_eq!(call("game_discovery_apply", current.clone()), result);
    let after = call("games_list", json!({}));
    assert!(after["data"]["catalogue"].as_array().unwrap().iter().all(|record| record["id"] != *game));
    let audit = server.manager.test_activity_events(&["mcp_approval_completed", "mcp_approval_stale"]);
    let events = audit.as_array().unwrap();
    assert_eq!(events.len(), 2, "{audit}");
    assert!(events.iter().any(|event| event["entityId"] == current["scanId"] && event["eventType"] == "mcp_approval_completed"));
    assert!(!audit.to_string().contains("Discovery Simulator"));
    assert!(!audit.to_string().contains("expectedPlan"));
}
