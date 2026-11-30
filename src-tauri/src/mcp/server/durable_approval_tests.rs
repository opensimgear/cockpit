use super::*;

#[test]
fn native_server_restart_retires_approval_and_retains_completed_identity() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = Server::open(manager.clone(), Some(path.clone()));
    let writer = server.create_credential("Restart fixture".into(), "write".into(), 0).unwrap();
    let token = writer["token"].as_str().unwrap();
    let port = || std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let initial_port = port();
    server.configure(SettingsUpdate { enabled: true, port: initial_port, expected_settings_revision: 1 }).unwrap();
    let call = |port, name, args| {
        let endpoint = format!("http://127.0.0.1:{port}/mcp");
        rpc(&endpoint, token, "tools/call", json!({"name":name,"arguments":args}))
            ["result"]["structuredContent"].clone()
    };
    let args = || json!({"operationId":uuid::Uuid::new_v4().to_string()});
    let waiting = args();
    let pending = call(initial_port, "activity_clear", waiting.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval");
    let completed = args();
    let approved = call(initial_port, "activity_clear", completed.clone());
    assert_eq!(approved["data"]["state"], "awaiting-approval");
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let native = mcp_tools::native_client(&format!("mcp-{}", principal.id));
    let ticket = manager.mcp_approval_authorization(&native).unwrap();
    server.resolve_approval(principal, ticket, completed["operationId"].as_str().unwrap(),
        approved["data"]["proposalId"].as_str().unwrap(), true);
    assert!(call(initial_port, "activity_clear", completed.clone())["data"].is_u64());
    let preserved = call(initial_port, "profile_create", json!({"name":"Afterrestartcheckpoint",
        "operationId":uuid::Uuid::new_v4().to_string()}));
    assert_eq!(preserved["ok"], true);
    server.shutdown();

    let restarted = Server::open(manager.clone(), Some(path));
    let next_port = port();
    let settings_revision = restarted.status()["settingsRevision"].as_u64().unwrap();
    restarted.configure(SettingsUpdate { enabled: true, port: next_port, expected_settings_revision: settings_revision }).unwrap();
    let stale = call(next_port, "operation_status", waiting.clone());
    assert_eq!(stale["data"]["state"], "stale");
    assert_eq!(stale["data"]["proposalId"], pending["data"]["proposalId"]);
    assert_eq!(call(next_port, "activity_clear", waiting)["error"]["code"], "approval_stale");
    let known = call(next_port, "operation_status", completed.clone());
    assert_eq!(known["data"]["state"], "completed");
    assert_eq!(known["data"]["proposalId"], approved["data"]["proposalId"]);
    assert_eq!(call(next_port, "activity_clear", completed.clone()), known["data"]["result"]);
    let changed = json!({"operationId":completed["operationId"],"name":"Different workflow"});
    assert_eq!(call(next_port, "profile_create", changed)["error"]["code"], "operation_conflict");
    let events = call(next_port, "activity_list", json!({"search":"Afterrestartcheckpoint"}));
    assert!(events["data"]["total"].as_u64().unwrap() > 0);
    restarted.shutdown();
}
