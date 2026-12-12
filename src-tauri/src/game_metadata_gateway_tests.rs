fn isolated_game_gateway(root: &std::path::Path) -> GatewayManager {
    let provider = MockProvider {
        ports: Mutex::default(),
        adapters: Mutex::default(),
        wrong_identity: AtomicBool::new(false),
    };
    GatewayManager::with_options_at(Arc::new(provider), false, Some(root.join("config.json")))
}

#[test]
fn tag_taxonomy_commit_rechecks_authorization_and_preserves_empty_persisted_map() {
    let directory = crate::test_directory();
    let manager = isolated_game_gateway(directory.path());
    let client = crate::mcp_tools::native_client("tag-taxonomy-revocation");
    manager.mcp_authorize_client(&client, true);
    let before = manager.games.status()["tags"].clone();
    let request = json!({"command":"game_tag_definitions_save","clientId":client,
        "tags":{},"expectedTags":before});
    let authority = manager.mcp_approval_authorization(&client).unwrap();
    let (revision, _, _, _) = manager.mcp_tag_approval_preview(&request, &authority).unwrap().unwrap();
    let mut approved = request.clone();
    approved["expectedRevision"] = json!(revision);
    // Both attempts have a valid removal approval and revision. Only the client epoch differs.
    manager.mcp_authorize_client(&client, false);
    manager.mcp_authorize_client(&client, true);
    let denied = manager.mcp_approved_tag_definitions(approved.clone(), authority);
    assert_eq!(denied["ok"], false, "{denied}");
    assert!(denied["error"].as_str().unwrap().contains("authorization"), "{denied}");
    assert_eq!(manager.games.status()["tags"], before);
    assert_eq!(manager.games.status()["libraryRevision"], revision);
    assert_eq!(manager.mcp_request(request.clone())["ok"], false);
    let authority = manager.mcp_approval_authorization(&client).unwrap();
    let accepted = manager.mcp_approved_tag_definitions(approved, authority);
    assert_eq!(accepted["ok"], true, "{accepted}");
    assert_eq!(accepted["state"]["games"]["tags"], json!({}));
    assert_eq!(manager.games.status()["tags"], json!({}));
    let stale = manager.mcp_request(request);
    assert_eq!(stale["ok"], false, "{stale}");
    assert_eq!(manager.games.status()["tags"], json!({}));
    manager.shutdown();
    drop(manager);
    let reopened = isolated_game_gateway(directory.path());
    assert_eq!(reopened.games.status()["tags"], json!({}));
    assert_eq!(reopened.games.status()["libraryRevision"], revision + 1);
    reopened.shutdown();
}

#[test]
fn manual_game_add_rechecks_authorization_and_leaves_discovery_untouched() {
    let manager=GatewayManager::mcp_test_manager();
    let client=crate::mcp_tools::native_client("manual-add-revocation");manager.mcp_authorize_client(&client,true);
    let directory=crate::test_directory();let executable=directory.path().join("Game.exe");std::fs::write(&executable,b"fixture").unwrap();
    let request=json!({"command":"game_add","clientId":client,"name":"Direct game","installPath":directory.path(),"executable":executable});
    let before=manager.games.status()["discovery"].clone();let captured=manager.capture_mcp_authorization(&client).unwrap();
    manager.mcp_authorize_client(&client,false);
    assert_eq!(manager.game_metadata_request(&request,captured.as_ref())["ok"],false);
    assert!(!manager.games.status()["catalogue"].as_array().unwrap().iter().any(|game|game["name"]=="Direct game"));
    manager.mcp_authorize_client(&client,true);let reply=manager.mcp_request(request);assert_eq!(reply["ok"],true,"{reply}");
    assert_eq!(manager.games.status()["discovery"],before);manager.shutdown();
}

#[test]
fn game_removal_requires_approval_and_matches_the_observed_library_revision() {
    let directory = crate::test_directory();
    let executable = directory.path().join("GatewayGame.exe");
    std::fs::write(&executable, b"fixture").unwrap();
    let manager = GatewayManager::mcp_test_manager();
    let client = crate::mcp_tools::native_client("approved-game-removal");
    manager.mcp_authorize_client(&client, true);
    let added = manager.mcp_request(json!({"command":"game_add","clientId":client,"name":"Gateway Game",
        "installPath":directory.path(),"executable":executable}));
    assert_eq!(added["ok"], true, "{added}");
    let game_id = added["state"]["games"]["addedGameId"].as_str().unwrap();
    let has_game = || manager.games.status()["catalogue"].as_array().unwrap().iter().any(|game| game["id"] == game_id);
    let removal = |expected| json!({"command":"game_remove","clientId":client,"gameId":game_id,"expectedRevision":expected});
    let state = manager.games.status();
    let revision = state["libraryRevision"].as_u64().expect("saved revision");
    assert!(has_game());

    let direct = manager.mcp_request(removal(revision));
    assert_eq!(direct["ok"], false, "{direct}");
    assert_eq!(manager.request(removal(revision))["ok"], false);
    assert!(has_game());

    let stale_ticket = manager.mcp_approval_authorization(&client).unwrap();
    let stale = manager.mcp_approved_game_remove(removal(revision + 1), stale_ticket);
    assert_eq!(stale["ok"], false, "{stale}");
    assert!(stale["error"].as_str().unwrap().contains("changed"));
    assert!(has_game());

    let ticket = manager.mcp_approval_authorization(&client).unwrap();
    let removed = manager.mcp_approved_game_remove(removal(revision), ticket);
    assert_eq!(removed["ok"], true, "{removed}");
    assert!(!has_game());
    assert_eq!(manager.games.status()["libraryRevision"], json!(revision + 1));
    assert!(executable.is_file());
    manager.shutdown();
}

#[test]
fn discovery_apply_rechecks_captured_mcp_authorization_before_registry_commit() {
    let manager = GatewayManager::mcp_test_manager();
    let client = crate::mcp_tools::native_client("discovery-apply-revocation");
    manager.mcp_authorize_client(&client, true);
    let directory = crate::test_directory();
    let root = directory.path().join("Standalone Game");
    std::fs::create_dir_all(&root).unwrap();
    let executable = root.join("Standalone.exe");
    std::fs::write(&executable, b"fixture").unwrap();
    let ready = manager.games.stage_test_discovery(vec![crate::game_library::Candidate {
        id: "disk:standalone-fixture".into(),
        client: "disk".into(),
        name: "Standalone Game".into(),
        install_path: root.to_string_lossy().into_owned(),
        executable_candidates: vec![executable.to_string_lossy().into_owned()],
        preferred_executable: None,
        game_id: None,
        kind: "game".into(),
        app_id: "standalone-fixture".into(),
        launcher: None,
        artwork: None,
    }]);
    let scan_id = ready["scanId"].as_str().unwrap().to_owned();
    let entry = ready["entries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["library"] == "disk")
        .expect("the fixture candidate should be reconciled");
    let game_id = entry["gameId"].as_str().unwrap().to_owned();
    let request = json!({"command":"game_discovery_apply","clientId":client,"scanId":scan_id,
        "actions":[{"id":entry["id"],"selected":true}]});
    let captured = manager.capture_mcp_authorization(&client).unwrap();
    assert!(captured.is_some());
    manager.mcp_authorize_client(&client, false);
    let denied = manager.game_metadata_request(&request, captured.as_ref());
    assert_eq!(denied["ok"], false, "{denied}");
    assert!(denied["error"].as_str().unwrap().contains("authorization"));
    assert!(!manager.games.status()["catalogue"]
        .as_array()
        .unwrap()
        .iter()
        .any(|game| game["id"] == game_id));
    manager.mcp_authorize_client(&client, true);
    let accepted = manager.mcp_request(request);
    assert_eq!(accepted["ok"], true, "{accepted}");
    assert!(manager.games.status()["catalogue"]
        .as_array()
        .unwrap()
        .iter()
        .any(|game| game["id"] == game_id));
    manager.shutdown();
}

#[test]
fn game_metadata_gateway_reads_and_saves_local_artwork_without_losing_an_accepted_crop() {
    use base64::Engine;
    let directory = crate::test_directory();
    let manager = isolated_game_gateway(directory.path());
    let executable = directory.path().join("Fixture.exe");
    std::fs::write(&executable, b"fixture").unwrap();
    let added = manager.request(json!({
        "command":"game_add", "clientId":CLIENT, "name":"Preview fixture",
        "installPath":directory.path(), "executable":executable,
    }));
    assert_eq!(added["ok"], true, "{added}");
    let id = added["state"]["games"]["addedGameId"].as_str().unwrap();
    let revision = added["state"]["games"]["libraryRevision"].as_u64().unwrap();
    let metadata = manager.request(json!({"command":"game_metadata_get","clientId":CLIENT,"gameId":id}));
    assert_eq!(metadata["state"]["gameMetadata"]["gameId"], id, "{metadata}");
    let artwork = manager.request(json!({"command":"game_artwork_list","clientId":CLIENT,"gameId":id}));
    assert_eq!(artwork["state"]["gameArtwork"]["gameId"], id, "{artwork}");

    let file = directory.path().join("fixture.png");
    image::RgbImage::from_pixel(160, 90, image::Rgb([16, 48, 96])).save(&file).unwrap();
    let preview = manager.request(json!({"command":"game_background_preview","clientId":CLIENT,"path":file}));
    assert_eq!(preview["ok"], true, "{preview}");
    assert_eq!(manager.games.status()["libraryRevision"], revision);
    let source = preview["state"]["games"]["backgroundPreview"]["image"].as_str().unwrap();
    let mut jpeg = base64::engine::general_purpose::STANDARD
        .decode(source.strip_prefix("data:image/jpeg;base64,").unwrap()).unwrap();
    // One JPEG comment makes a valid image cross the ordinary 64 KiB gateway limit.
    let padding = 60_000_u16;
    let mut comment = vec![0xff, 0xfe];
    comment.extend((padding + 2).to_be_bytes());
    comment.resize(usize::from(padding) + 4, b'x');
    jpeg.splice(2..2, comment);
    let image = format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(jpeg));
    let crop = json!({"x":0.0,"y":0.0,"width":1.0,"height":1.0});
    let mut save = json!({"command":"game_background_save","clientId":CLIENT,"gameId":id,"imageData":image,"crop":crop});
    assert!(save.to_string().len() > 65_536);
    let mut invalid_crop = save.clone();
    invalid_crop["crop"]["height"] = json!(0.5);
    let rejected = manager.request(invalid_crop);
    assert_eq!(rejected["ok"], false);
    assert!(rejected["error"].as_str().unwrap().contains("16:9"));
    assert_eq!(manager.games.status()["libraryRevision"], revision);
    let saved = manager.request(save.clone());
    assert_eq!(saved["ok"], true, "{}", saved["error"]);
    assert_eq!(saved["state"]["games"]["libraryRevision"], revision + 1);

    save["imageData"] = json!("x".repeat(GAME_METADATA_REQUEST_LIMIT));
    let denied = manager.request(save);
    assert_eq!(denied["ok"], false);
    assert_eq!(denied["error"], "Invalid game metadata client or request.");
    manager.shutdown();
    drop(manager);
    let paths = crate::games::Paths::in_directory(directory.path());
    let persisted = crate::game_installations::Store::new(paths.installations).load().unwrap().unwrap();
    assert_eq!(persisted.revision, revision + 1);
    let background = &persisted.backgrounds[id];
    assert_eq!(json!(background.crop), crop);
    let asset = directory.path().join("game-artwork").join(background.image.strip_prefix("artwork:").unwrap());
    assert!(image::open(asset).is_ok());
    assert_eq!(std::fs::read(executable).unwrap(), b"fixture");
}

#[test]
fn metadata_gateway_accepts_bounded_high_resolution_preview_envelopes() {
    let manager = GatewayManager::mcp_test_manager();
    let client = crate::mcp_tools::native_client("large-background-preview");
    manager.mcp_authorize_client(&client, true);
    let request = json!({
        "command":"game_background_save",
        "clientId":client,
        "gameId":"game-fixture-123",
        "imageData":format!("data:image/jpeg;base64,{}", "A".repeat(90_000)),
        "crop":{"x":0.0,"y":0.0,"width":1.0,"height":1.0}
    });
    assert!(request.to_string().len() > 65_536);
    assert!(request.to_string().len() <= crate::gateways::GAME_METADATA_REQUEST_LIMIT);
    let response = manager.mcp_request(request);
    assert_eq!(response["ok"], false, "unknown game should still be rejected");
    assert_eq!(response["error"], "Choose an existing game background.", "{response}");
    manager.shutdown();
}

#[test]
fn artwork_gateway_rejects_invalid_envelopes_without_acquiring_control() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let client = crate::mcp_tools::native_client("artwork-inspection");
    manager.mcp_authorize_client(&client, true);
    let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
    let game = manager.game_admission.write().unwrap();
    let profile = manager.profile_admission.write().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    let reading = manager.clone();
    let reader = std::thread::spawn(move || {
        let responses = [
            reading.mcp_request(json!({"command":"game_artwork_list","clientId":client,"gameId":"missing-game"})),
            reading.request(json!({"command":"game_artwork_list","gameId":"missing-game"})),
            reading.mcp_request(json!({"command":"game_artwork_preview","clientId":client,"gameId":"missing-game","artworkId":"x".repeat(9000)})),
        ];
        sender.send(responses).unwrap();
    });
    let responses = receiver.recv_timeout(Duration::from_secs(2));
    drop(game);drop(profile);reader.join().unwrap();
    let [missing, anonymous, oversized] = responses.expect("Artwork inspection must bypass control admission");
    assert_eq!(missing["error"], "Choose a discovered game.");
    assert_eq!(anonymous["error"], "Invalid game artwork request.");
    assert_eq!(oversized["error"], "Invalid game artwork request.");
    assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire), epoch);
    manager.shutdown();
}

#[test]
fn game_get_state_bypasses_manager_admission_and_keeps_envelope_validation() {
    struct CachedCatalogue;
    impl crate::game_discovery::Platform for CachedCatalogue {
        fn catalogue(&self, _: &BTreeMap<String, String>) -> Vec<Value> {
            vec![]
        }
        fn validate(&self, _: &str, _: &str) -> Result<(), String> {
            panic!("status cannot validate installations")
        }
        fn launch(&self, _: &Value) -> Result<crate::game_discovery::ProcessIdentity, String> {
            panic!("status cannot launch")
        }
        fn find(
            &self,
            _: &Value,
        ) -> Result<Option<crate::game_discovery::ProcessIdentity>, String> {
            Ok(None)
        }
        fn alive(&self, _: &crate::game_discovery::ProcessIdentity) -> Result<bool, String> {
            Ok(false)
        }
    }
    let directory = crate::test_directory();
    let (mut manager, provider) = setup();
    Arc::get_mut(&mut manager).unwrap().games = Arc::new(crate::games::GamesRuntime::test_runtime(
        Arc::new(|_| panic!("status cannot address hardware")),
        crate::games::Paths::in_directory(directory.path()),
        Arc::new(CachedCatalogue),
    ));
    let profile = manager.profile_admission.write().unwrap();
    let game = manager.game_admission.write().unwrap();
    let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
    let reading = manager.clone();
    let (completed, responses) = mpsc::channel();
    let reader = std::thread::spawn(move || {
        completed
            .send([
                request(&reading, "game_get_state", None, json!({})),
                request(
                    &reading,
                    "game_get_state",
                    None,
                    json!({"profileId":"forged"}),
                ),
                reading.request(json!({"command":"game_get_state"})),
                request(
                    &reading,
                    "game_get_state",
                    None,
                    json!({"extra":"x".repeat(65_536)}),
                ),
            ])
            .unwrap();
    });
    let response = responses.recv_timeout(Duration::from_secs(2));
    drop(game);
    drop(profile);
    reader.join().unwrap();
    let [valid, unknown, anonymous, oversized] =
        response.expect("Passive game state must bypass manager admission");
    assert_eq!(valid["ok"], true, "{valid}");
    assert!(valid["state"]["games"]["catalogue"].is_array());
    for rejected in [unknown, anonymous, oversized] {
        assert_eq!(rejected["ok"], false, "{rejected}");
    }
    assert_eq!(
        manager.profile_admission_epoch.load(Ordering::Acquire),
        epoch
    );
    assert!(provider.adapters.lock().unwrap().is_empty());
    manager.shutdown();
    assert_eq!(
        request(&manager, "game_get_state", None, json!({}))["ok"],
        false
    );
}
