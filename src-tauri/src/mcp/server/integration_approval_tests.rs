use super::*;

#[test]
fn external_access_changes_require_desktop_approval_and_recheck_settings_revision() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let writer = server.create_credential("Requesting client".into(), "write".into(), 0).unwrap();
    let target = server.create_credential("Target reader".into(), "read".into(), 1).unwrap();
    let token = writer["token"].as_str().unwrap();
    let free_port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let port = free_port();
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 2 }).unwrap();
    let endpoint = |port| format!("http://127.0.0.1:{port}/mcp");
    let call = |port, name, arguments| {
        rpc(&endpoint(port), token, "tools/call", json!({"name":name,"arguments":arguments}))
            ["result"]["structuredContent"].clone()
    };
    let revision = || server.status()["settingsRevision"].as_u64().unwrap();
    let id = &target["credential"]["id"];
    let request = || json!({"id":id,"operationId":uuid::Uuid::new_v4().to_string(),"expectedSettingsRevision":revision()});
    let submit = |args: &Value| call(port, "mcp_credential_revoke", args.clone());
    let resolve = |args: &Value, pending: &Value| {
        let generation = server.state.lock().unwrap().generation;
        let principal = server.authenticate(token, generation).unwrap();
        let native = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authorization = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(principal, authorization, args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(), true);
    };
    let status = |port, args: &Value| call(port, "operation_status", json!({"operationId":args["operationId"]}));
    let stale = request();
    let pending = submit(&stale);
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(submit(&stale), pending);
    assert!(server.status()["credentials"].as_array().unwrap().iter().any(|entry| entry["id"] == *id));
    let mut tampered = stale.clone();
    tampered["id"] = writer["credential"]["id"].clone();
    assert_eq!(submit(&tampered)["error"]["code"], "operation_conflict");
    let other = server.create_credential("Other desktop reader".into(), "read".into(), revision()).unwrap();
    resolve(&stale, &pending);
    assert_eq!(status(port, &stale)["data"]["state"], "stale");
    assert!(server.status()["credentials"].as_array().unwrap().iter().any(|entry| entry["id"] == *id));

    let revoke = request();
    let pending = submit(&revoke);
    assert_eq!(pending["data"]["state"], "awaiting-approval");
    resolve(&revoke, &pending);
    assert_eq!(status(port, &revoke)["data"]["state"], "completed");
    assert!(!server.status()["credentials"].as_array().unwrap().iter().any(|entry| entry["id"] == *id));
    assert_eq!(submit(&revoke)["ok"], true);

    let generation = server.state.lock().unwrap().generation;
    let old_principal = server.authenticate(token, generation).unwrap();
    let new_port = free_port();
    let listener = json!({"enabled":true,"port":new_port,"operationId":uuid::Uuid::new_v4().to_string(),
        "expectedSettingsRevision":revision()});
    let pending = call(port, "mcp_settings_update", listener.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(server.status()["port"], port);
    resolve(&listener, &pending);
    assert_eq!(server.status()["port"], new_port);
    assert_eq!(status(new_port, &listener)["data"]["state"], "completed");
    let other_id = other["credential"]["id"].as_str().unwrap();
    let generation = server.state.lock().unwrap().generation;
    let current_principal = server.authenticate(token, generation).unwrap();
    let now = std::time::Instant::now();
    assert!(server.revoke_credential_approved(other_id, revision(), &old_principal.into(), now + Duration::from_secs(10))
        .unwrap_err().contains("authorization"));
    assert!(server.revoke_credential_approved(other_id, revision(), &current_principal.into(), now)
        .unwrap_err().contains("expired"));
    assert!(server.status()["credentials"].as_array().unwrap().iter().any(|entry| entry["id"] == other_id));
    let audit = server.manager.test_activity_events(&["mcp_approval_completed"]);
    assert_eq!(audit.as_array().unwrap().len(), 2, "{audit}");
    assert!(!audit.to_string().contains("Target reader"));
}

#[test]
fn approved_issuance_hands_tokens_only_to_the_desktop_once() {
    use tauri::test::{mock_builder, mock_context, noop_assets};
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let app = mock_builder().manage(server.clone())
        .invoke_handler(tauri::generate_handler![mcp_settings_get, mcp_credential_take])
        .build(mock_context(noop_assets())).unwrap();
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default()).build().unwrap();
    let desktop = |command, body| super::super::ipc_tests::invoke(&window, command, body);
    let take = |id| desktop("mcp_credential_take", json!({"id":id}));
    let desktop_status = || desktop("mcp_settings_get", json!({})).unwrap();
    let writer = server.create_credential("Requesting client".into(), "write".into(), 0).unwrap();
    let target = server.create_credential("Existing reader".into(), "read".into(), 1).unwrap();
    let token = writer["token"].as_str().unwrap();
    let old_id = target["credential"]["id"].as_str().unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 2 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| {
        rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":arguments}))
            ["result"]["structuredContent"].clone()
    };
    let generation = server.state.lock().unwrap().generation;
    let resolve = |args: &Value, pending: &Value| {
        let principal = server.authenticate(token, generation).unwrap();
        let native = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authorization = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(principal, authorization, args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(), true);
    };
    let submit = |tool, args: &Value| {
        let pending = call(tool, args.clone());
        assert_eq!(pending["data"]["state"], "awaiting-approval");
        assert!(!pending.to_string().contains("osg_mcp_"));
        pending
    };
    let issue = json!({"name":"Approved reader","scope":"read","expectedSettingsRevision":3,
        "operationId":uuid::Uuid::new_v4().to_string()});
    let pending = submit("mcp_credential_create", &issue);
    assert_eq!(server.status()["settingsRevision"], 3);
    assert!(desktop_status().get("approvedTokenId").is_none());
    resolve(&issue, &pending);
    let receipt = call("mcp_credential_create", issue.clone());
    assert_eq!(receipt["data"]["tokenDelivery"], "desktop");
    let created_id = receipt["data"]["credential"]["id"].as_str().unwrap();
    assert_eq!(desktop_status()["approvedTokenId"], created_id);
    assert!(!receipt.to_string().contains("osg_mcp_"));
    let status = call("operation_status", json!({"operationId":issue["operationId"]}));
    assert_eq!(status["data"]["state"], "completed");
    assert!(!status.to_string().contains("osg_mcp_"));
    assert!(call("mcp_settings_get", json!({}))["data"].get("approvedTokenId").is_none());
    assert!(take(old_id).is_err());

    let rotate = || json!({"id":old_id,"expectedSettingsRevision":4,
        "operationId":uuid::Uuid::new_v4().to_string()});
    let blocked = rotate();
    let pending = submit("mcp_credential_rotate", &blocked);
    resolve(&blocked, &pending);
    assert_eq!(call("mcp_credential_rotate", blocked)["ok"], false);
    assert_eq!(server.status()["settingsRevision"], 4);
    assert!(server.authenticate(target["token"].as_str().unwrap(), generation).is_some());
    let shown = take(created_id).unwrap();
    assert!(server.authenticate(shown["token"].as_str().unwrap(), generation).is_some());
    assert!(take(created_id).is_err());
    assert_eq!(server.status()["settingsRevision"], 4);

    let replace = rotate();
    let pending = submit("mcp_credential_rotate", &replace);
    resolve(&replace, &pending);
    let receipt = call("mcp_credential_rotate", replace);
    assert_eq!(receipt["data"]["tokenDelivery"], "desktop");
    assert!(!receipt.to_string().contains("osg_mcp_"));
    assert!(server.authenticate(target["token"].as_str().unwrap(), generation).is_none());
    assert_eq!(receipt["data"]["credential"]["scope"], "read");
    let new_id = receipt["data"]["credential"]["id"].as_str().unwrap();
    assert_ne!(new_id, old_id);
    let shown = take(new_id).unwrap();
    assert!(server.authenticate(shown["token"].as_str().unwrap(), generation).is_some());
    assert!(take(new_id).is_err());
    let events = server.manager.test_activity_events(&["mcp_approval_completed", "mcp_approval_failed"]);
    assert_eq!(events.as_array().unwrap().len(), 3);
    assert!(!events.to_string().contains("osg_mcp_"));
}
