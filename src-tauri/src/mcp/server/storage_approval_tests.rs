use super::*;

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
    let unqueued = call("storage_restart", json!({"operationId":make_id()}));
    assert_eq!(unqueued["error"]["code"], "native_rejected", "{unqueued}");
    let backup = &created["data"]["backup"]["id"];
    let revision = &created["data"]["status"]["revision"];
    for command in ["storage_remove", "storage_restore"] {
        let direct = server.manager.mcp_request(json!({
            "command":command,"clientId":"native-storage-approval-test","id":backup,
            "expectedRevision":revision,"confirmed":true
        }));
        assert!(direct["error"].as_str().unwrap().contains("explicit approved request"), "{direct}");
    }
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
    server.resolve_approval(principal.clone(), authority.clone(), &remove_id, pending_remove["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("storage_status", json!({}))["data"]["backups"][0]["id"], *backup);

    let restart_id = make_id();
    let restart = json!({"operationId":restart_id});
    let pending_restart = call("storage_restart", restart.clone());
    assert_eq!(pending_restart["data"]["state"], "awaiting-approval", "{pending_restart}");
    assert_eq!(call("storage_restart", restart.clone()), pending_restart);
    assert_eq!(call("operation_cancel", restart.clone())["data"]["state"], "cancelled");
    server.resolve_approval(principal.clone(), authority.clone(), &restart_id, pending_restart["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("operation_status", restart)["data"]["state"], "cancelled");
    assert_eq!(call("storage_status", json!({}))["data"]["pendingRestore"], *backup);

    let direct = server.manager.mcp_request(json!({"command":"storage_restart","clientId":mcp_tools::native_client(&client)}));
    assert!(direct["error"].as_str().unwrap().contains("explicit approved request"), "{direct}");
    let stale_id = make_id();
    let stale = call("storage_restart", json!({"operationId":stale_id}));
    assert_eq!(stale["data"]["state"], "awaiting-approval", "{stale}");
    let record = database.read("storage", "pending-restore").unwrap().unwrap();
    database.commit(&[osg_persistence::Change {
        domain: "storage",
        key: "pending-restore",
        expected_revision: database.revision("storage", "pending-restore").unwrap(),
        payload: Some(&record.payload),
    }]).unwrap();
    server.resolve_approval(principal.clone(), authority.clone(), &stale_id, stale["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("operation_status", json!({"operationId":stale_id}))["data"]["state"], "stale");

    let approved_id = make_id();
    let approved = call("storage_restart", json!({"operationId":approved_id}));
    assert_eq!(approved["data"]["state"], "awaiting-approval", "{approved}");
    server.resolve_approval(principal.clone(), authority.clone(), &approved_id, approved["data"]["proposalId"].as_str().unwrap(), true);
    let outcome = call("operation_status", json!({"operationId":approved_id}));
    assert_eq!(outcome["data"]["state"], "failed", "{outcome}");
    assert!(outcome["data"]["result"]["error"]["message"].as_str().unwrap().contains("native desktop Cockpit"), "{outcome}");

    let removed_id = make_id();
    let removed = call("storage_restart", json!({"operationId":removed_id}));
    database.commit(&[osg_persistence::Change {
        domain: "storage",
        key: "pending-restore",
        expected_revision: database.revision("storage", "pending-restore").unwrap(),
        payload: None,
    }]).unwrap();
    server.resolve_approval(principal, authority, &removed_id, removed["data"]["proposalId"].as_str().unwrap(), true);
    assert_eq!(call("operation_status", json!({"operationId":removed_id}))["data"]["state"], "stale");
}
