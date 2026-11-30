use super::*;

fn rpc(endpoint: &str, token: &str, method: &str, params: Value) -> Value {
    tests::request(endpoint, Some(token), json!({"jsonrpc":"2.0","id":1,"method":method,"params":params}))
        .unwrap().into_json().unwrap()
}

#[test]
fn profile_delete_waits_for_desktop_and_cannot_be_replayed_after_cancel() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let created = server.create_credential("Profile editor".into(), "write".into(), 0).unwrap();
    let token = created["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { expected_settings_revision: 1, enabled: true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| {
        rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))
            ["result"]["structuredContent"].clone()
    };
    let created = call("profile_create", json!({"name":"Delete test","operationId":uuid::Uuid::new_v4().to_string()}));
    let document = &created["data"]["document"];
    let id = document["id"].clone();
    assert!(id.is_string(), "{created}");
    let operation = uuid::Uuid::new_v4().to_string();
    let delete = json!({"id":id,"expectedRevision":document["revision"],"operationId":operation});
    let pending = call("profile_delete", delete.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(call("profile_delete", delete.clone()), pending);
    assert_eq!(call("profile_get", json!({"id":id}))["ok"], true);
    let mut changed = delete.clone();
    changed["expectedRevision"] = json!(document["revision"].as_u64().unwrap()+1);
    assert_eq!(call("profile_delete", changed)["error"]["code"], "operation_conflict");

    let status = || call("operation_status", json!({"operationId":operation}));
    assert_eq!(status()["data"]["proposalId"], pending["data"]["proposalId"]);
    assert_eq!(call("operation_cancel", json!({"operationId":operation}))["data"]["state"], "cancelled");
    assert_eq!(status()["data"]["state"], "cancelled");
    assert_eq!(call("profile_delete", delete.clone())["error"]["code"], "approval_cancelled");
    assert_eq!(call("profile_get", json!({"id":id}))["ok"], true);

    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let client = format!("mcp-{}", principal.id);
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    server.resolve_approval(principal.clone(), authority.clone(), &operation, pending["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("profile_get", json!({"id":id}))["ok"], true);

    let next = uuid::Uuid::new_v4().to_string();
    let mut delete = delete;
    delete["operationId"] = json!(next);
    let pending = call("profile_delete", delete.clone());
    let proposal = pending["data"]["proposalId"].as_str().unwrap();
    server.resolve_approval(principal.clone(), authority.clone(), &next, &operation, true);
    assert_eq!(call("profile_get", json!({"id":id}))["ok"], true);
    server.resolve_approval(principal, authority, &next, proposal, true);
    assert_eq!(call("profile_delete", delete)["ok"], true);
    assert_eq!(call("profile_get", json!({"id":id}))["ok"], false);

    let audit = server.manager.request(json!({"command":"activity_query","clientId":"approval-audit-test",
        "activityFilter":{"eventTypes":["mcp_approval_proposed","mcp_approval_cancelled","mcp_approval_approved","mcp_approval_completed"]}}));
    assert_eq!(audit["ok"], true, "{audit}");
    let events = audit["state"]["activity"]["events"].as_array().unwrap();
    assert_eq!(events.len(), 5, "{audit}");
    for (operation, expected) in [
        (&operation, &["mcp_approval_proposed", "mcp_approval_cancelled"][..]),
        (&next, &["mcp_approval_proposed", "mcp_approval_approved", "mcp_approval_completed"][..]),
    ] {
        let stages: Vec<_> = events.iter().rev().filter(|event| {
            event["detail"].as_str().unwrap().contains(operation.as_str())
        }).map(|event| event["eventType"].as_str().unwrap()).collect();
        assert_eq!(stages, expected);
    }
    for event in events {
        assert_eq!(event["entityId"], id);
        assert_eq!(event["source"], "mcp");
    }
    let audit = audit.to_string();
    assert!(!audit.contains(token));
    assert!(!audit.contains("Delete test"));
    assert!(!audit.contains("Profile editor"));
}

pub(super) fn listen_observations(endpoint: &str, token: &str, uris: &[&str]) -> impl Iterator<Item = Value> {
    use std::io::{BufRead, BufReader};
    let stream = ureq::post(endpoint).timeout(Duration::from_secs(5))
        .set("Accept", "application/json, text/event-stream")
        .set("MCP-Protocol-Version", VERSIONS[1])
        .set("Mcp-Method", "subscriptions/listen")
        .set("Authorization", &format!("Bearer {token}"))
        .send_json(json!({"jsonrpc":"2.0","id":42,"method":"subscriptions/listen","params":{
            "notifications":{"resourceSubscriptions":uris},
            "_meta":{"io.modelcontextprotocol/protocolVersion":VERSIONS[1],
                "io.modelcontextprotocol/clientInfo":{"name":"observation-test","version":"1"},
                "io.modelcontextprotocol/clientCapabilities":{}}
        }})).unwrap();
    assert!(stream.header("Content-Type").unwrap().starts_with("text/event-stream"));
    BufReader::new(stream.into_reader()).lines().filter_map(|line| {
        let line = line.unwrap();
        line.strip_prefix("data:").map(|data| serde_json::from_str(data).unwrap())
    })
}

#[test]
fn game_removal_requires_desktop_approval_for_the_observed_library_revision() {
    let directory = crate::test_directory();
    let executable = directory.path().join("test-simulator.exe");
    std::fs::write(&executable, b"MZ").unwrap();
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server.create_credential("Game librarian".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { expected_settings_revision: 1, enabled: true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))["result"]["structuredContent"].clone();
    let new_operation = || uuid::Uuid::new_v4().to_string();
    let added = call("game_add", json!({"name":"Test simulator","installPath":directory.path(),"executable":executable,"operationId":new_operation()}));
    assert_eq!(added["ok"], true, "{added}");
    let target = &added["data"]["gameId"];
    let catalogue = || call("games_list", json!({}))["data"].clone();
    let revision = catalogue()["libraryRevision"].as_u64().expect("saved library revision");
    let retire = |revision, operation: &str| json!({"gameId":target,"expectedRevision":revision,"operationId":operation});
    let operation = new_operation();
    let original = retire(revision, &operation);
    let proposal = call("game_remove", original.clone());
    assert_eq!(proposal["data"]["state"], "awaiting-approval", "{proposal}");
    assert_eq!(call("game_remove", original), proposal);
    let mut forged = retire(revision, &new_operation());
    forged["confirmed"] = json!(true);
    assert_eq!(call("game_remove", forged)["error"]["code"], "invalid_arguments");

    let renamed = call("game_save", json!({"gameId":target,"name":"Renamed simulator","operationId":new_operation()}));
    assert_eq!(renamed["ok"], true, "{renamed}");
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&format!("mcp-{}", principal.id))).unwrap();
    server.resolve_approval(principal.clone(), authority.clone(), &operation, proposal["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("operation_status", json!({"operationId":operation}))["data"]["state"], "stale");
    let approved_id = new_operation();
    let after_rename = catalogue();
    assert!(after_rename["catalogue"].as_array().unwrap().iter().any(|game| game["id"] == *target && game["name"] == "Renamed simulator"));
    let current = retire(after_rename["libraryRevision"].as_u64().unwrap(), &approved_id);
    let proposal = call("game_remove", current.clone());
    server.resolve_approval(principal, authority, &approved_id, proposal["data"]["proposalId"].as_str().unwrap(), true);
    let removed = call("game_remove", current);
    assert_eq!(removed["data"]["removed"], true, "{removed}");
    assert!(catalogue()["catalogue"].as_array().unwrap().iter().all(|game| game["id"] != *target));
    assert!(executable.is_file());
    let audit = server.manager.test_activity_events(&["mcp_approval_completed", "mcp_approval_stale"]);
    let events = audit.as_array().unwrap();
    assert_eq!(events.len(), 2, "{audit}");
    assert!(events.iter().all(|event| event["entityId"] == *target && event["category"] == "games"));
    assert!(!audit.to_string().contains("Renamed simulator"));
}

#[path = "discovery_approval_tests.rs"]
mod discovery_approval_tests;
#[path = "tag_approval_tests.rs"]
mod tag_approval_tests;
#[path = "activity_approval_tests.rs"]
mod activity_approval_tests;
#[path = "integration_approval_tests.rs"]
mod integration_approval_tests;
#[cfg(windows)]
#[path = "integration_removal_approval_tests.rs"]
mod integration_removal_approval_tests;
#[path = "retired_recovery_approval_tests.rs"]
mod retired_recovery_approval_tests;
#[path = "companion_pairing_approval_tests.rs"]
mod companion_pairing_approval_tests;
#[path = "companion_revocation_tests.rs"]
mod companion_revocation_tests;
#[path = "companion_assignment_approval_tests.rs"]
mod companion_assignment_approval_tests;
#[cfg(windows)]
#[path = "companion_listener_approval_tests.rs"]
mod companion_listener_approval_tests;
#[path = "durable_approval_tests.rs"]
mod durable_approval_tests;

#[test]
fn mcp_shutdown_drains_an_admitted_approval_before_activity_stops() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = Server::open(manager.clone(), None);
    let active = server.approval_lifecycle.read().unwrap();
    let worker = server.clone();
    let (finished, completion) = std::sync::mpsc::channel();
    let shutdown = std::thread::spawn(move || {
        worker.shutdown();
        worker.manager.shutdown();
        finished.send(()).unwrap();
    });
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while !server.state.lock().unwrap().closed {
        assert!(std::time::Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(completion.recv_timeout(Duration::from_millis(30)), Err(std::sync::mpsc::RecvTimeoutError::Timeout));
    manager.record_mcp_approvals(vec![crate::activity::event(
        "profiles", "mcp_approval_completed", "info", "Test approval outcome".into(), None, None,
    )]);
    assert_eq!(manager.test_activity_events(&["mcp_approval_completed"]).as_array().unwrap().len(), 1);
    drop(active);
    completion.recv_timeout(Duration::from_secs(3)).unwrap();
    shutdown.join().unwrap();
}

#[test]
fn backup_restore_cannot_be_authorized_by_mcp_arguments_and_queues_only_after_desktop_decision() {
    let root = crate::test_directory();
    let database = osg_persistence::Database::open(root.path().join("cockpit.sqlite3")).unwrap();
    let manager = GatewayManager::mcp_test_manager_with_backup(database.clone(), root.path().to_owned());
    let server = Server::open(Arc::new(manager), None);
    let writer = server.create_credential("Backup editor".into(), "write".into(), 0).unwrap();
    let token = writer["token"].as_str().unwrap();
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    server.configure(SettingsUpdate { expected_settings_revision: 1, enabled: true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))["result"]["structuredContent"].clone();
    let make_id = || uuid::Uuid::new_v4().to_string();
    let created = call("storage_create", json!({"expectedRevision":0,"operationId":make_id()}));
    assert_eq!(created["ok"], true, "{created}");
    let backup = &created["data"]["backup"]["id"];
    let revision = &created["data"]["status"]["revision"];
    let forged = call("storage_restore", json!({"id":backup,"expectedRevision":revision,"operationId":make_id(),"confirmed":true}));
    assert_eq!(forged["error"]["code"], "invalid_arguments");

    let remove_id = make_id();
    let remove = json!({"id":backup,"expectedRevision":revision,"operationId":remove_id});
    let pending_remove = call("storage_remove", remove.clone());
    assert_eq!(pending_remove["data"]["state"], "awaiting-approval", "{pending_remove}");
    let restore_id = make_id();
    let restore = json!({"id":backup,"expectedRevision":revision,"operationId":restore_id});
    let proposed = call("storage_restore", restore.clone());
    assert_eq!(proposed["data"]["state"], "awaiting-approval", "{proposed}");
    assert_eq!(call("storage_restore", restore.clone()), proposed);
    assert!(database.read("storage", "pending-restore").unwrap().is_none());
    assert_eq!(call("storage_status", json!({}))["data"]["backups"][0]["id"], *backup);

    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let client = format!("mcp-{}", principal.id);
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&client)).unwrap();
    server.resolve_approval(principal.clone(), authority.clone(), &restore_id, proposed["data"]["proposalId"].as_str().unwrap(), true);
    assert!(database.read("storage", "pending-restore").unwrap().is_some());
    assert_eq!(call("storage_status", json!({}))["data"]["pendingRestore"], *backup);
    let retained = call("storage_restore", restore);
    assert_eq!(retained["data"]["restartRequired"], true, "{retained}");
    assert_eq!(call("operation_status", json!({"operationId":remove_id}))["data"]["state"], "stale");
    let audit = server.manager.test_activity_events(&["mcp_approval_completed", "mcp_approval_stale"]);
    let events = audit.as_array().unwrap();
    assert_eq!(events.len(), 2, "{audit}");
    assert!(events.iter().any(|event| event["eventType"] == "mcp_approval_completed"
        && event["message"] == "Backup restore was queued for restart."
        && event["detail"].as_str().unwrap().contains(restore_id.as_str())));
    assert!(events.iter().any(|event| event["eventType"] == "mcp_approval_stale"
        && event["detail"].as_str().unwrap().contains(remove_id.as_str())));
    server.resolve_approval(principal, authority, &remove_id, pending_remove["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("storage_status", json!({}))["data"]["backups"][0]["id"], *backup);
}

#[test]
fn http_resources_tool_results_and_capacity_remain_bounded_and_authenticated() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let created = server.create_credential("Transport writer".into(), "write".into(), 0).unwrap();
    let token = created["token"].as_str().unwrap();
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    server.configure(SettingsUpdate { expected_settings_revision:1, enabled:true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let info = rpc(&endpoint, token, "initialize", json!({"protocolVersion":VERSIONS[0],"capabilities":{},"clientInfo":{"name":"native-transport-test","version":"1"}}));
    assert_eq!(info["result"]["serverInfo"]["name"], "opensimgear-cockpit");
    assert_ne!(info["result"]["capabilities"]["resources"]["subscribe"], true);
    assert!(rpc(&endpoint, token, "tools/list", json!({"cursor":"unexpected"}))["error"].is_object());
    let catalogue = rpc(&endpoint, token, "tools/list", json!({}));
    let listed_tools = catalogue["result"]["tools"].as_array().unwrap();
    let restore = listed_tools.iter().find(|tool| tool["name"] == "storage_restore").unwrap();
    assert_eq!(restore["_meta"]["opensimgear.org/effect"]["default"], "destructive");
    assert!(rpc(&endpoint, token, "resources/list", json!({"cursor":"unexpected"}))["error"].is_object());
    let resources = rpc(&endpoint, token, "resources/list", json!({}));
    let listed = resources["result"]["resources"].as_array().unwrap();
    assert!(!listed.is_empty());
    for resource in listed {
        let result = rpc(&endpoint, token, "resources/read", json!({"uri":resource["uri"]}));
        let text = result["result"]["contents"][0]["text"].as_str().unwrap_or_else(|| panic!("Resource read failed: {result}"));
        assert_eq!(serde_json::from_str::<Value>(text).unwrap()["ok"], true);
    }
    assert!(rpc(&endpoint, token, "resources/read", json!({"uri":"cockpit://missing"}))["error"].is_object());
    let status = rpc(&endpoint, token, "tools/call", json!({"name":"mcp_settings_get","arguments":{}}));
    assert_eq!(status["result"]["structuredContent"]["ok"], true);
    assert_eq!(status["result"]["structuredContent"]["data"]["settingsRevision"], 2);
    let invalid = rpc(&endpoint, token, "tools/call", json!({"name":"mcp_settings_update","arguments":{}}));
    assert_eq!(invalid["result"]["isError"], true);
    let operation = uuid::Uuid::new_v4().to_string();
    let params = json!({"name":"mcp_credential_create","arguments":{"name":"Through HTTP","scope":"read","expectedSettingsRevision":2,"operationId":operation}});
    let result = rpc(&endpoint, token, "tools/call", params);
    assert_eq!(result["result"]["structuredContent"]["ok"], true);
    assert_eq!(result["result"]["structuredContent"]["data"]["state"], "awaiting-approval");
    assert_eq!(server.status()["credentials"].as_array().unwrap().len(), 1);
    let permits = server.calls.clone().try_acquire_many_owned(12).unwrap();
    let busy = rpc(&endpoint, token, "tools/call", json!({"name":"mcp_settings_get","arguments":{}}));
    assert_eq!(busy["result"]["structuredContent"]["error"]["code"], "busy");
    assert!(rpc(&endpoint, token, "resources/read", json!({"uri":"cockpit://status"}))["error"].is_object());
    // Stop/recovery calls retain their reserved admission capacity.
    let urgent = rpc(&endpoint, token, "tools/call", json!({"name":"profile_stop","arguments":{}}));
    assert_ne!(urgent["result"]["structuredContent"]["error"]["code"], "busy");
    drop(permits);
    server.shutdown();
}

#[test]
fn modern_observation_stream_delivers_baseline_and_closes_on_revocation() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let created = server.create_credential("Observation reader".into(), "read".into(), 0).unwrap();
    let token = created["token"].as_str().unwrap();
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    server.configure(SettingsUpdate { expected_settings_revision:1, enabled:true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let uri = "cockpit://observations/profiles.library";
    let listed = rpc(&endpoint, token, "resources/list", json!({}));
    let listed = listed["result"]["resources"].as_array().unwrap();
    for uri in [uri, "cockpit://observations/profiles.resources", "cockpit://observations/controllers.inventory"] {
        assert!(listed.iter().any(|entry| entry["uri"] == uri
            && entry["mimeType"] == "application/json"));
    }
    assert!(!listed.iter().any(|entry| entry["uri"] == "cockpit://observations/workspace.state"),
        "An unstarted workspace has no current resource");
    let preference = "cockpit://observations/preferences.theme";
    for key in crate::persistence::ui::OBSERVED_KEYS {
        let uri = format!("cockpit://observations/preferences.{key}");
        assert!(listed.iter().any(|entry| entry["uri"] == uri));
    }
    assert!(!listed.iter().any(|entry| entry["uri"] == "cockpit://observations/settings.mcp"));
    let read = rpc(&endpoint, token, "resources/read", json!({"uri":preference}));
    let baseline: Value = serde_json::from_str(read["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    let original = baseline["frame"]["payload"]["value"].as_bool().unwrap();
    let revision: u64 = baseline["frame"]["payload"]["revision"].as_str().unwrap().parse().unwrap();
    let mut cursor = json!({
        "topic":baseline["frame"]["topic"], "session":baseline["frame"]["session"],
        "generation":baseline["frame"]["generation"], "revision":baseline["frame"]["revision"]
    });
    let read_after = |cursor: &Value| rpc(&endpoint, token, "resources/read", json!({
        "uri":preference, "_meta":{"opensimgear.com/observationCursor":cursor}
    }));
    let snapshot = |reply: Value| -> Value {
        serde_json::from_str(reply["result"]["contents"][0]["text"].as_str().unwrap()).unwrap()
    };
    assert_eq!(snapshot(read_after(&cursor))["cursorStatus"], "unchanged");
    let mut preferences = listen_observations(&endpoint, token, &[preference]);
    assert_eq!(preferences.next().unwrap()["method"], "notifications/subscriptions/acknowledged");
    assert_eq!(preferences.next().unwrap()["params"]["uri"], preference);
    let saved = server.manager.request(json!({"command":"ui_preferences_save","clientId":"mcp-preferences-fixture",
        "key":"theme","expectedRevision":revision,"value":!original}));
    assert_eq!(saved["ok"], true, "{saved}");
    let change = preferences.next().unwrap();
    assert_eq!(change["params"]["uri"], preference);
    assert_eq!(change["params"]["_meta"]["opensimgear.com/observation"]["payload"]["value"], !original);
    assert_eq!(snapshot(read_after(&cursor))["cursorStatus"], "advanced");
    let restored = server.manager.request(json!({"command":"ui_preferences_save","clientId":"mcp-preferences-fixture",
        "key":"theme","expectedRevision":revision+1,"value":original}));
    assert_eq!(restored["ok"], true, "{restored}");
    let restored_preference = preferences.next().unwrap();
    assert_eq!(restored_preference["params"]["uri"], preference);
    assert_eq!(restored_preference["params"]["_meta"]["opensimgear.com/observation"]["payload"]["value"], original);
    let gap = snapshot(read_after(&cursor));
    assert_eq!(gap["cursorStatus"], "gap");
    assert_eq!(gap["frame"]["payload"]["value"], original);
    cursor["session"] = json!("previous-session");
    assert_eq!(snapshot(read_after(&cursor))["cursorStatus"], "replaced");
    cursor["revision"] = json!("01");
    assert!(read_after(&cursor)["error"].is_object());
    assert_eq!(rpc(&endpoint, token, "resources/templates/list", json!({}))
        ["result"]["resourceTemplates"][0]["uriTemplate"], "cockpit://observations/{topic}");
    let read = rpc(&endpoint, token, "resources/read", json!({"uri":uri}));
    let body: Value = serde_json::from_str(read["result"]["contents"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["frame"]["kind"], "snapshot");

    let missing = "cockpit://observations/can.inputs.00112233445566778899aabb.00112233445566778899aabbccddeeff";
    assert!(rpc(&endpoint, token, "resources/read", json!({"uri":missing}))["error"].is_object());
    let mut unavailable = listen_observations(&endpoint, token, &[uri, missing]);
    assert_eq!(unavailable.next().unwrap()["method"], "notifications/subscriptions/acknowledged");
    assert!(unavailable.next().unwrap()["error"].is_object());
    drop(unavailable);

    let permits = server.subscriptions.try_acquire_many(7).unwrap();
    let mut busy = listen_observations(&endpoint, token, &[uri]);
    assert_eq!(busy.next().unwrap()["method"], "notifications/subscriptions/acknowledged");
    assert!(busy.next().unwrap()["error"].is_object());
    assert!(rpc(&endpoint, token, "tools/list", json!({}))["result"]["tools"].is_array());
    drop(busy);
    drop(permits);

    let mut stream = listen_observations(&endpoint, token, &[uri,uri,"cockpit://unknown"]);
    let ack = stream.next().unwrap();
    assert_eq!(ack["method"], "notifications/subscriptions/acknowledged");
    let snapshot = stream.next().unwrap();
    assert_eq!(snapshot["method"], "notifications/resources/updated");
    assert_eq!(snapshot["params"]["uri"], uri);
    assert_eq!(snapshot["params"]["_meta"]["opensimgear.com/observation"]["kind"], "snapshot");
    let created = server.manager.request(json!({"command":"profile_create",
        "clientId":"mcp-observation-fixture","name":"Observed stream change"}));
    assert_eq!(created["ok"], true, "{created}");
    let change = stream.next().unwrap();
    assert_eq!(change["method"], "notifications/resources/updated");
    assert!(change["params"]["_meta"]["opensimgear.com/observation"].to_string().contains("Observed stream change"));
    let id = server.status()["credentials"][0]["id"].as_str().unwrap().to_owned();
    server.revoke_credential(&id, 2).unwrap();
    assert_eq!(stream.next().unwrap()["id"], 42);
    assert_eq!(preferences.next().unwrap()["id"], 42, "The idle preference stream must close without another update");
    server.shutdown();
}

#[test]
fn live_observation_rechecks_external_credential_revocation_before_delivery() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), Some(path.clone()));
    let created = server.create_credential("External revocation reader".into(), "read".into(), 0).unwrap();
    let token = created["token"].as_str().unwrap();
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    server.configure(SettingsUpdate { expected_settings_revision: 1, enabled: true, port }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let uri = "cockpit://observations/profiles.library";
    let mut stream = listen_observations(&endpoint, token, &[uri]);
    assert_eq!(stream.next().unwrap()["method"], "notifications/subscriptions/acknowledged");
    assert_eq!(stream.next().unwrap()["method"], "notifications/resources/updated");
    let mut external = Store::open(Some(path));
    let mut updated = external.settings.clone();
    updated.credentials.clear();
    external.save(updated).unwrap();
    let result = server.manager.request(json!({"command":"profile_create",
        "clientId":"mcp-external-revocation-fixture","name":"Post-revocation update"}));
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(stream.next().unwrap()["id"], 42);
    server.shutdown();
}

#[test]
fn transport_limits_preserve_operation_identity_without_returning_oversized_data() {
    assert_eq!(transport::bounded(json!({"ok":true})), json!({"ok":true}));
    let large = json!({"ok":true,"data":"a".repeat(RESPONSE_LIMIT / 2)});
    assert_eq!(transport::bounded(large)["error"]["code"], "response_limit");
    let id = json!(uuid::Uuid::new_v4().to_string());
    let error = transport::operation_error("outcome_pending", "Reconcile", Some(id.clone()));
    assert_eq!(error["operationId"], id);
    assert!(transport::operation_error("native_failure", "Inspect", Some(json!(1))).get("operationId").is_none());
}

#[test]
fn debug_controller_streaming_requires_write_credentials() {
    let server=Server::open(Arc::new(GatewayManager::mcp_test_manager()),None);
    let reader=server.create_credential("Debug reader".into(),"read".into(),0).unwrap();
    let writer=server.create_credential("Debug writer".into(),"write".into(),1).unwrap();
    let reservation=std::net::TcpListener::bind("127.0.0.1:0").unwrap();let port=reservation.local_addr().unwrap().port();drop(reservation);
    server.configure(SettingsUpdate{expected_settings_revision:2,enabled:true,port}).unwrap();
    let generation=server.state.lock().unwrap().listener.as_ref().unwrap().generation;
    let reader=server.authenticate(reader["token"].as_str().unwrap(),generation).unwrap();
    let writer=server.authenticate(writer["token"].as_str().unwrap(),generation).unwrap();
    let input=crate::mcp_tools::is_mutation("profile_debug_controller_input");
    let status=crate::mcp_tools::is_mutation("profile_debug_controller_status");
    assert!(input);assert!(!status);
    assert!(!server.authorized(&reader,input));assert!(server.authorized(&reader,status));
    assert!(server.authorized(&writer,input));
    server.shutdown();
}
