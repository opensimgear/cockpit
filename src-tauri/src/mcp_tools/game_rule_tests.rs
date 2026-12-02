use super::*;

#[test]
fn game_rule_mcp_preserves_priority_revision_replay_and_removal() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let directory = crate::test_directory();
    let executable = directory.path().join("Rule Game.exe");
    std::fs::write(&executable, b"fixture executable").unwrap();
    let tools = Tools::new(manager.clone());
    let client = "game-rule-mcp";
    let registered = tools.call("game_add", json!({
        "operationId":uuid::Uuid::new_v4().to_string(),"name":"Rule Game",
        "installPath":directory.path(),"executable":executable,
    }), client);
    assert_eq!(registered["ok"], true, "{registered}");
    let game_id = registered["data"]["gameId"].as_str().expect("Registered game identity");
    let read = || tools.call("local_settings_get", json!({"scope":"game-rule","gameId":game_id}), client);
    let original = read();
    assert_eq!(original["ok"], true, "{original}");
    assert!(original["data"]["settings"]["rule"].is_null());
    let args = json!({"operationId":uuid::Uuid::new_v4().to_string(),"scope":"game-rule",
        "gameId":game_id,"expectedSettingsRevision":original["data"]["revision"],
        "expectedActiveOwner":null,"settings":{"profileId":osg_profiles::DEFAULT_PROFILE_ID,"priority":-7,"enabled":false}});
    let saved = tools.call("local_settings_save", args.clone(), client);
    if cfg!(windows) {
        assert_eq!(saved["ok"], true, "{saved}");
        assert_eq!(saved["data"]["settings"]["rule"]["priority"], -7);
        assert_eq!(saved["data"]["settings"]["rule"]["enabled"], false);
        assert_eq!(tools.call("local_settings_save", args.clone(), client), saved);
        let mut stale = args;
        stale["operationId"] = json!(uuid::Uuid::new_v4().to_string());
        stale["settings"]["priority"] = json!(11);
        assert_eq!(tools.call("local_settings_save", stale, client)["ok"], false);
        assert_eq!(read()["data"]["settings"]["rule"]["priority"], -7);
        let current = read();
        let remove = json!({"operationId":uuid::Uuid::new_v4().to_string(),"scope":"game-rule",
            "gameId":game_id,"expectedSettingsRevision":current["data"]["revision"],
            "expectedActiveOwner":null,"settings":{"remove":true}});
        let removed = tools.call("local_settings_save", remove.clone(), client);
        assert_eq!(removed["ok"], true, "{removed}");
        assert!(read()["data"]["settings"]["rule"].is_null());
        assert_eq!(tools.call("local_settings_save", remove, client), removed);
    } else {
        assert_eq!(saved["ok"], false, "Native automatic selection requires process monitoring");
        assert_eq!(read(), original, "An unsupported host must not persist a rule");
    }
    assert!(read()["data"]["profileSession"]["owner"].is_null());
    manager.shutdown();
}
