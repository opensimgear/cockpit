use super::*;

#[cfg(windows)]
#[test]
fn pairing_intent_is_visible_and_cancellable_only_by_its_mcp_owner() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let companion_port = listener.local_addr().unwrap().port();
    drop(listener);
    let enabled = manager.request(json!({"command":"companion_enable","clientId":"native-test-window",
        "companion":{"address":"127.0.0.1","port":companion_port,"advertisedHost":"127.0.0.1",
        "discovery":false,"expectedSettingsRevision":0}}));
    assert_eq!(enabled["ok"],true,"{enabled}");
    let server = Server::open(manager, None);
    let owner = server.create_credential("Pairing initiator".into(), "write".into(), 0).unwrap();
    let foreign = server.create_credential("Other pairing operator".into(), "write".into(), 1).unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate {enabled:true,port,expected_settings_revision:2}).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |credential: &Value, name, args| rpc(&endpoint, credential["token"].as_str().unwrap(), "tools/call",
        json!({"name":name,"arguments":args}))["result"]["structuredContent"].clone();
    let started = call(&owner,"companion_pair_offer",json!({"kind":"desktop","operationId":uuid::Uuid::new_v4().to_string()}));
    assert_eq!(started["data"]["pairingRequest"]["state"],"awaiting-desktop","{started}");
    assert!(started["data"].get("pairing").is_none());
    let id = started["data"]["pairingRequest"]["id"].clone();
    assert!(call(&foreign,"companion_inventory",json!({}))["data"].get("pairingRequest").is_none());
    let cancel = || json!({"pairingId":id,"operationId":uuid::Uuid::new_v4().to_string()});
    assert_eq!(call(&foreign,"companion_pair_cancel",cancel())["ok"],false);
    assert_eq!(call(&owner,"companion_inventory",json!({}))["data"]["pairingRequest"]["id"],id);
    assert_eq!(call(&owner,"companion_pair_cancel",cancel())["data"]["pairingRequest"]["state"],"cancelled");
    assert!(call(&owner,"companion_inventory",json!({}))["data"].get("pairingRequest").is_none());

    let another = call(&owner,"companion_pair_offer",json!({"kind":"desktop","operationId":uuid::Uuid::new_v4().to_string()}));
    assert_eq!(another["ok"],true,"{another}");
    let disabled = server.manager.request(json!({"command":"companion_disable","clientId":"native-test-window",
        "companion":{"expectedSettingsRevision":enabled["state"]["companions"]["listener"]["settingsRevision"]}}));
    assert_eq!(disabled["ok"],true,"{disabled}");
    assert!(call(&owner,"companion_inventory",json!({}))["data"].get("pairingRequest").is_none());
}

#[test]
fn mcp_companion_pairing_requires_a_live_trusted_decision_for_the_exact_request() {
    let (manager, request_id, companion_id) =
        GatewayManager::mcp_test_manager_with_pending_companion();
    let server = Server::open(Arc::new(manager), None);
    let writer = server
        .create_credential("Pairing test".into(), "write".into(), 0)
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
            json!({"name":name,"arguments":arguments}),
        )["result"]["structuredContent"]
            .clone()
    };
    let inventory = || call("companion_inventory", json!({}))["data"]["host"].clone();
    let request = || json!({"requestId":request_id,"companionId":companion_id,"operationId":uuid::Uuid::new_v4().to_string()});
    let submit = |args: &Value| {
        let pending = call("companion_approve", args.clone());
        assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
        assert_eq!(call("companion_approve", args.clone()), pending);
        pending
    };
    let resolve = |args: &Value, pending: &Value| {
        let generation = server.state.lock().unwrap().generation;
        let principal = server.authenticate(token, generation).unwrap();
        let native = mcp_tools::native_client(&format!("mcp-{}", principal.id));
        let authority = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(
            principal,
            authority,
            args["operationId"].as_str().unwrap(),
            pending["data"]["proposalId"].as_str().unwrap(),
            true,
        );
    };

    assert_eq!(inventory()["clients"], json!([]));
    assert_eq!(inventory()["pending"][0]["requestId"], request_id);
    let cancelled = request();
    let pending = submit(&cancelled);
    let mut changed = cancelled.clone();
    changed["companionId"] = json!("other-installation");
    assert_eq!(
        call("companion_approve", changed)["error"]["code"],
        "operation_conflict"
    );
    let cancellation = call(
        "operation_cancel",
        json!({"operationId":cancelled["operationId"]}),
    );
    assert_eq!(cancellation["data"]["state"], "cancelled", "{cancellation}");
    resolve(&cancelled, &pending);
    assert_eq!(inventory()["clients"], json!([]));

    let approved = request();
    let pending = submit(&approved);
    let superseded = request();
    let superseded_proposal = submit(&superseded);
    resolve(&approved, &pending);
    let receipt = call("companion_approve", approved.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(call("companion_approve", approved), receipt);
    assert!(!receipt.to_string().contains(r#""token":"#));
    assert!(!receipt.to_string().contains(r#""secret":"#));
    let clients = inventory()["clients"].as_array().unwrap().clone();
    assert_eq!(clients.len(), 1);
    assert_eq!(clients[0]["companionId"], companion_id);
    resolve(&superseded, &superseded_proposal);
    let outcome = call(
        "operation_status",
        json!({"operationId":superseded["operationId"]}),
    );
    assert_eq!(outcome["data"]["state"], "stale", "{outcome}");
    assert_eq!(inventory()["clients"].as_array().unwrap(), &clients);

    let audit = server.manager.test_activity_events(&[
        "mcp_approval_completed",
        "mcp_approval_cancelled",
        "mcp_approval_stale",
    ]);
    assert_eq!(audit.as_array().unwrap().len(), 3);
    assert!(!audit.to_string().contains(&request_id));
    assert!(!audit.to_string().contains(&companion_id));
}
