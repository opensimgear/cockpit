use super::*;

#[test]
fn mcp_companion_assignment_changes_approve_exact_installations_and_preserve_cancelled_state() {
    let (manager, old, new, instance, publication) =
        GatewayManager::mcp_test_manager_with_companion_assignment();
    let server = Server::open(Arc::new(manager), None);
    let writer = server
        .create_credential("Assignment approval test".into(), "write".into(), 0)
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
    let assigned = || {
        inventory()["instances"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["instanceId"] == instance)
            .cloned()
    };
    let operation = || uuid::Uuid::new_v4().to_string();
    let submit = |name, args: &Value| {
        let pending = call(name, args.clone());
        assert_eq!(
            pending["data"]["state"], "awaiting-approval",
            "{name}: {pending}"
        );
        assert_eq!(call(name, args.clone()), pending);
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

    assert_eq!(assigned().unwrap()["companionId"], old);
    let before = inventory();
    let takeover = || {
        json!({"instanceId":instance,"companionId":new,
        "expectedHostToken":before["snapshotToken"],"operationId":operation()})
    };
    let cancelled = takeover();
    let pending = submit("companion_takeover", &cancelled);
    let mut changed = cancelled.clone();
    changed["companionId"] = json!(old);
    assert_eq!(
        call("companion_takeover", changed)["error"]["code"],
        "operation_conflict"
    );
    let cancellation = call(
        "operation_cancel",
        json!({"operationId":cancelled["operationId"]}),
    );
    assert_eq!(cancellation["data"]["state"], "cancelled", "{cancellation}");
    resolve(&cancelled, &pending);
    assert_eq!(inventory(), before);

    let transfer = takeover();
    let pending = submit("companion_takeover", &transfer);
    let stale = takeover();
    let stale_prompt = submit("companion_takeover", &stale);
    resolve(&transfer, &pending);
    let receipt = call("companion_takeover", transfer.clone());
    assert_eq!(receipt["ok"], true, "{receipt}");
    assert_eq!(call("companion_takeover", transfer), receipt);
    assert_eq!(assigned().unwrap()["companionId"], new);
    resolve(&stale, &stale_prompt);
    let state = call(
        "operation_status",
        json!({"operationId":stale["operationId"]}),
    );
    assert_eq!(state["data"]["state"], "stale", "{state}");

    let replacement = json!({"instanceId":instance,"companionId":old, "publicationHash":publication,
        "expectedHostToken":inventory()["snapshotToken"],"operationId":operation()});
    let pending = submit("companion_assign", &replacement);
    assert_eq!(assigned().unwrap()["companionId"], new);
    resolve(&replacement, &pending);
    assert_eq!(call("companion_assign", replacement)["ok"], true);
    assert_eq!(assigned().unwrap()["companionId"], old);

    let remove = json!({"instanceId":instance,"expectedHostToken":inventory()["snapshotToken"],"operationId":operation()});
    let pending = submit("companion_unassign", &remove);
    assert!(assigned().is_some());
    resolve(&remove, &pending);
    assert_eq!(call("companion_unassign", remove)["ok"], true);
    assert!(assigned().is_none());
    assert_eq!(inventory()["clients"].as_array().unwrap().len(), 2);
}
