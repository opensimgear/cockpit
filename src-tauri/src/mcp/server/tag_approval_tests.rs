use super::*;

#[test]
fn taxonomy_removal_requires_desktop_approval_and_preserves_changed_assignments() {
    let folder = crate::test_directory();
    let executable = folder.path().join("TaxonomySimulator.exe");
    std::fs::write(&executable, b"MZ").unwrap();
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server.create_credential("Tag editor".into(), "write".into(), 0).unwrap();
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
    let created = call("game_add", json!({"name":"Test simulator","installPath":folder.path(),
        "executable":executable,"operationId":operation()}));
    assert_eq!(created["ok"], true, "{created}");
    let game = &created["data"]["gameId"];
    let tags = || call("game_tags_list", json!({}))["data"]["tags"].clone();
    let original = tags();
    let mut proposed = original.clone();
    assert!(proposed.as_object_mut().unwrap().remove("racing").is_some());
    let args = || json!({"tags":proposed,"expectedTags":original,"operationId":operation()});
    let first = args();
    let pending = call("game_tag_definitions_save", first.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(tags(), original);
    assert_eq!(call("game_tag_definitions_save", first.clone()), pending);
    let mut forged = first.clone();
    forged["expectedRevision"] = json!(1);
    assert_eq!(call("game_tag_definitions_save", forged)["error"]["code"], "invalid_arguments");
    let assignment = call("game_tags_save", json!({"gameId":game,"tagIds":["racing","flight"],
        "expectedTagIds":[],"operationId":operation()}));
    assert_eq!(assignment["ok"], true, "{assignment}");
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&format!("mcp-{}", principal.id))).unwrap();
    let resolve = |args: &Value, proposal: &Value| server.resolve_approval(principal.clone(), authority.clone(),
        args["operationId"].as_str().unwrap(), proposal["data"]["proposalId"].as_str().unwrap(), true);
    resolve(&first, &pending);
    assert_eq!(call("operation_status", json!({"operationId":first["operationId"]}))["data"]["state"], "stale");
    assert_eq!(tags(), original);
    let second = args();
    let pending = call("game_tag_definitions_save", second.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    resolve(&second, &pending);
    let receipt = call("game_tag_definitions_save", second.clone());
    assert_eq!(receipt["data"]["tags"], proposed, "{receipt}");
    assert_eq!(call("game_tag_definitions_save", second), receipt);
    let catalogue = call("games_list", json!({}));
    let row = catalogue["data"]["catalogue"].as_array().unwrap().iter().find(|row| row["id"] == *game).unwrap();
    assert_eq!(row["tagIds"], json!(["flight"]));
    let audit = server.manager.test_activity_events(&["mcp_approval_completed", "mcp_approval_stale"]);
    assert_eq!(audit.as_array().unwrap().len(), 2, "{audit}");
    assert!(audit.as_array().unwrap().iter().all(|event| event["entityId"] == "game-tags"));
    assert!(!audit.to_string().contains("Racing"));
}
