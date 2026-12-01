use super::*;

#[test]
fn controller_reassignment_approval_fences_evidence_and_preserves_identity_on_disk() {
    std::fs::create_dir_all(".tmp").unwrap();
    let fixture = tempfile::tempdir_in(".tmp").unwrap();
    let path = fixture.path().join("controllers.json");
    let (manager, remembered, observed) = GatewayManager::mcp_test_manager_with_reassignment(path.clone());
    let server = Server::open(Arc::new(manager), None);
    let credential = server.create_credential("Controller editor".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 1 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| -> Value {
        tests::request(&endpoint, Some(token), json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}})).unwrap().into_json::<Value>().unwrap()
            ["result"]["structuredContent"].clone()
    };
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&format!("mcp-{}", principal.id))).unwrap();
    let preview = || call("controller_reassign_preview", json!({"sourceId":remembered,"observedId":observed}));
    let request = |evidence: &Value| json!({"sourceId":remembered,"observedId":observed,
        "expectedInventoryHash":evidence["data"]["expectedInventoryHash"],"expectedActiveOwner":null,
        "operationId":uuid::Uuid::new_v4()});
    let decide = |args: &Value, proposal: &Value, approve| server.resolve_approval(
        principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
        proposal["data"]["proposalId"].as_str().unwrap(), approve,
    );
    let status = |args: &Value| call("operation_status", json!({"operationId":args["operationId"]}));

    let first = preview();
    assert_eq!(first["ok"], true, "{first}");
    assert_eq!(first["data"]["profileReferences"], json!({"retained":[],"retired":[]}));
    let mut wrong_owner = request(&first);
    wrong_owner["expectedActiveOwner"] = json!({"session":uuid::Uuid::new_v4(),"generation":1,
        "profileId":uuid::Uuid::new_v4(),"profileRevision":1,"gameId":null});
    let rejected = call("controller_reassign", wrong_owner);
    assert_eq!(rejected["error"]["code"], "revision_conflict", "{rejected}");
    let args = request(&first);
    let pending = call("controller_reassign", args.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(call("controller_reassign", args.clone()), pending);
    assert_eq!(preview(), first);
    let renamed = server.manager.request(json!({"command":"controller_update","clientId":"trusted-desktop-fixture",
        "sourceId":remembered,"name":"Remembered wheel","role":"wheelbase"}));
    assert_eq!(renamed["ok"], true, "{renamed}");
    decide(&args, &pending, true);
    let stale = status(&args);
    assert_eq!(stale["data"]["state"], "stale", "{stale}");
    assert_eq!(stale["data"]["result"]["error"]["code"], "revision_conflict");

    let current = preview();
    assert_ne!(first["data"]["expectedInventoryHash"], current["data"]["expectedInventoryHash"]);
    let approved = request(&current);
    let waiting = call("controller_reassign", approved.clone());
    assert_eq!(waiting["data"]["state"], "awaiting-approval", "{waiting}");
    decide(&approved, &waiting, true);
    let outcome = status(&approved);
    assert_eq!(outcome["data"]["state"], "completed", "{outcome}");
    let receipt = &outcome["data"]["result"]["data"];
    assert_eq!(receipt["persisted"], true);
    assert_eq!(receipt["source"]["id"], remembered);
    assert_eq!(receipt["source"]["name"], "Remembered wheel");
    assert_eq!(receipt["retiredSourceId"], observed);
    assert_eq!(preview()["ok"], false);
    assert_eq!(call("controller_reassign", approved), outcome["data"]["result"]);
    server.shutdown();

    let reopened = osg_controller_input::ControllerService::new(Some(path), false);
    let retained = reopened.request(&json!({"command":"controller_inspect","sourceId":remembered})).unwrap();
    assert_eq!(retained["source"]["name"], "Remembered wheel");
    assert!(reopened.request(&json!({"command":"controller_inspect","sourceId":observed})).is_err());
}

#[test]
fn controller_forget_requires_approval_and_removes_only_the_reviewed_offline_record() {
    std::fs::create_dir_all(".tmp").unwrap();
    let fixture = tempfile::tempdir_in(".tmp").unwrap();
    let path = fixture.path().join("controllers.json");
    let (manager, remembered, observed) = GatewayManager::mcp_test_manager_with_reassignment(path.clone());
    let server = Server::open(Arc::new(manager), None);
    let inspect = |id: &str| json!({"command":"controller_inspect","sourceId":id});
    assert!(server.manager.controllers.request(&inspect(&remembered)).is_ok());
    let persisted = osg_controller_input::ControllerService::new(Some(path.clone()), false);
    assert!(persisted.request(&inspect(&remembered)).is_ok());
    drop(persisted);
    let credential = server.create_credential("Controller cleanup".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 1 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| -> Value {
        tests::request(&endpoint, Some(token), json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}})).unwrap().into_json::<Value>().unwrap()
            ["result"]["structuredContent"].clone()
    };
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let authority = server.manager.mcp_approval_authorization(&mcp_tools::native_client(&format!("mcp-{}", principal.id))).unwrap();
    let preview = |id: &str| call("controller_forget_preview", json!({"sourceId":id}));
    let request = |evidence: &Value| json!({"sourceId":remembered,"expectedInventoryHash":evidence["data"]["expectedInventoryHash"],
        "expectedActiveOwner":null,"operationId":uuid::Uuid::new_v4()});
    let decide = |args: &Value, proposal: &Value, approve| server.resolve_approval(
        principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
        proposal["data"]["proposalId"].as_str().unwrap(), approve,
    );
    let status = |args: &Value| call("operation_status", json!({"operationId":args["operationId"]}));

    let evidence = preview(&remembered);
    assert_eq!(evidence["ok"], true, "{evidence}");
    assert_eq!(evidence["data"]["source"]["online"], false);
    assert_eq!(evidence["data"]["profileReferences"], json!({"retired":[]}));
    assert_eq!(preview(&observed)["ok"], false);
    let denied = request(&evidence);
    let pending = call("controller_forget", denied.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    decide(&denied, &pending, false);
    assert_eq!(status(&denied)["data"]["state"], "rejected");
    assert_eq!(preview(&remembered), evidence);

    let stale = request(&evidence);
    let pending = call("controller_forget", stale.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    let renamed = server.manager.request(json!({"command":"controller_update","clientId":"trusted-desktop-fixture",
        "sourceId":remembered,"name":"Remembered wheel","role":"wheelbase"}));
    assert_eq!(renamed["ok"], true, "{renamed}");
    decide(&stale, &pending, true);
    assert_eq!(status(&stale)["data"]["state"], "stale");

    let approved = request(&preview(&remembered));
    let pending = call("controller_forget", approved.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    decide(&approved, &pending, true);
    let outcome = status(&approved);
    assert_eq!(outcome["data"]["state"], "completed", "{outcome}");
    assert_eq!(outcome["data"]["result"]["data"], json!({"sourceId":remembered,"forgotten":true,
        "persisted":true,"profileReferences":{"retired":[]}}));
    assert_eq!(call("controller_forget", approved), outcome["data"]["result"]);
    assert!(server.manager.controllers.request(&inspect(&observed)).is_ok());
    server.shutdown();

    let reopened = osg_controller_input::ControllerService::new(Some(path), false);
    assert!(reopened.request(&inspect(&remembered)).is_err());
    assert!(reopened.request(&inspect(&observed)).is_ok());
}
