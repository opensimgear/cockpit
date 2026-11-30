use super::*;

#[test]
fn game_artwork_reset_approval_binds_saved_revision_and_replays_receipt() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let directory = crate::test_directory();
    let executable = directory.path().join("ArtworkFixture.exe");
    std::fs::write(&executable, b"fixture").unwrap();
    let artwork = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures/artwork/landscape.jpg")
        .canonicalize()
        .unwrap();
    let portal = "game-artwork-approval-portal";
    let added = manager.request(json!({"command":"game_add","clientId":portal,
        "name":"Artwork Approval Fixture","installPath":directory.path(),"executable":executable,
        "imagePath":artwork}));
    assert_eq!(added["ok"], true, "{added}");
    let game_id = added["state"]["games"]["addedGameId"].as_str().unwrap();
    let game = || {
        manager.request(json!({"command":"game_get_state","clientId":portal}))["state"]["games"]
            ["catalogue"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == game_id)
            .unwrap()
            .clone()
    };
    let original = game();
    assert!(original["background"]["image"].is_string(), "{original}");

    let server = Server::open(manager.clone(), None);
    let writer = server
        .create_credential("Artwork operator".into(), "write".into(), 0)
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
            json!({
                "name":name,"arguments":arguments
            }),
        )["result"]["structuredContent"]
            .clone()
    };
    let resolve = |args: &Value, proposal: &Value| {
        let generation = server.state.lock().unwrap().generation;
        let principal = server.authenticate(token, generation).unwrap();
        let native_client = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authority = manager.mcp_approval_authorization(&native_client).unwrap();
        server.resolve_approval(
            principal,
            authority,
            args["operationId"].as_str().unwrap(),
            proposal["data"]["proposalId"].as_str().unwrap(),
            true,
        );
    };
    let request =
        || json!({"operationId":uuid::Uuid::new_v4().to_string(),"gameId":game_id,"path":null});
    let id = |args: &Value| json!({"operationId":args["operationId"]});
    let submit = |args: &Value| {
        let pending = call("game_background_save", args.clone());
        assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
        assert_eq!(call("game_background_save", args.clone()), pending);
        pending
    };

    let cancelled = request();
    let pending = submit(&cancelled);
    let mut altered = cancelled.clone();
    altered["gameId"] = json!("alternate-game");
    assert_eq!(
        call("game_background_save", altered)["error"]["code"],
        "operation_conflict"
    );
    assert_eq!(game()["background"], original["background"]);
    assert_eq!(
        call("operation_cancel", id(&cancelled))["data"]["state"],
        "cancelled"
    );
    resolve(&cancelled, &pending);
    assert_eq!(game()["background"], original["background"]);

    let stale = request();
    let pending = submit(&stale);
    let cropped = call(
        "game_background_save",
        json!({"operationId":uuid::Uuid::new_v4().to_string(),
        "gameId":game_id,"positionX":21.0}),
    );
    assert_eq!(cropped["ok"], true, "{cropped}");
    let newer = game();
    assert_ne!(newer["background"], original["background"]);
    resolve(&stale, &pending);
    let status = call("operation_status", id(&stale));
    assert_eq!(status["data"]["state"], "stale", "{status}");
    assert_eq!(game()["background"], newer["background"]);

    let approved = request();
    let pending = submit(&approved);
    resolve(&approved, &pending);
    let receipt = call("game_background_save", approved.clone());
    assert_eq!(receipt["data"]["gameId"], game_id, "{receipt}");
    assert_eq!(receipt["data"]["reset"], true, "{receipt}");
    assert!(receipt["data"].get("background").is_none());
    assert_eq!(call("game_background_save", approved.clone()), receipt);
    assert_eq!(
        call("operation_status", id(&approved))["data"]["state"],
        "completed"
    );
    assert!(game()["background"].is_null());
}
