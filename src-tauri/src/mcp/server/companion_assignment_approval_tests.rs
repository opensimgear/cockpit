use super::*;

#[tokio::test]
async fn yolo_unassign_keeps_the_live_assignment_until_the_desktop_approves() {
    use super::execution::{ApprovalPolicy, Invocation};
    let (manager, owner, _, instance, _) = GatewayManager::mcp_test_manager_with_companion_assignment();
    let server = Server::open(Arc::new(manager), None);
    let caller = Caller::Assistant(server.start_assistant_run(RunProvider::ManagedAcp, 1).unwrap());
    let invoke = |name: &str, args: Value| {
        let invocation = Invocation::new(name.into(), args.as_object().unwrap().clone());
        server.execute_tool(caller.clone(), invocation.with_approval(ApprovalPolicy::Automatic))
    };
    let inventory = || invoke("companion_inventory", json!({}));
    let unassign = |args| invoke("companion_unassign", args);
    let before = inventory().await["data"]["host"].clone();
    assert_eq!(before["instances"][0]["companionId"], owner);
    assert_eq!(before["instances"][0]["instanceId"], instance);
    let request = || json!({"instanceId":instance,"expectedHostToken":before["snapshotToken"],
        "operationId":uuid::Uuid::new_v4()});
    let decide = |args: &Value, proposal: &Value, approved| {
        let native = mcp_tools::native_client(&caller.client_key());
        let authority = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(
            caller.clone(), authority, args["operationId"].as_str().unwrap(),
            proposal["data"]["proposalId"].as_str().unwrap(), approved,
        );
    };
    let declined = request();
    let pending = unassign(declined.clone()).await;
    assert_eq!(inventory().await["data"]["host"]["instances"], before["instances"],
        "Yolo removed a direct assignment before desktop review");
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(unassign(declined.clone()).await, pending);
    decide(&declined, &pending, false);
    decide(&declined, &pending, true);
    assert_eq!(unassign(declined).await["error"]["code"], "approval_rejected");
    assert_eq!(inventory().await["data"]["host"], before);
    let approved = request();
    let pending = unassign(approved.clone()).await;
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(inventory().await["data"]["host"], before);
    decide(&approved, &pending, true);
    let receipt = unassign(approved.clone()).await;
    assert_eq!(receipt["ok"], true, "{receipt}");
    let after = inventory().await["data"]["host"].clone();
    assert_eq!(after["instances"], json!([]));
    assert_eq!(after["clients"], before["clients"]);
    assert_ne!(after["snapshotToken"], before["snapshotToken"]);
    assert_eq!(unassign(approved).await, receipt);
    assert_eq!(inventory().await["data"]["host"], after);
    server.shutdown();
}

#[tokio::test]
async fn yolo_publication_changes_require_exact_current_desktop_approval() {
    use super::execution::{ApprovalPolicy, Invocation};
    use base64::{engine::general_purpose::STANDARD, Engine};
    let (manager, old, _, instance, initial_hash) = GatewayManager::mcp_test_manager_with_companion_assignment();
    let server = Server::open(Arc::new(manager), None);
    let caller = Caller::Assistant(server.start_assistant_run(RunProvider::ManagedAcp, 1).unwrap());
    let invoke = |name: &str, args: Value| {
        let invocation = Invocation::new(name.into(), args.as_object().unwrap().clone());
        server.execute_tool(caller.clone(), invocation.with_approval(ApprovalPolicy::Automatic))
    };
    let inventory = || invoke("companion_inventory", json!({}));
    let commit = |args| invoke("companion_publish_commit", args);
    let operation = || uuid::Uuid::new_v4();
    let upload = || async {
        let bytes = include_bytes!("../../../../scripts/fixtures/compiled-flight-publication.json");
        let begun = invoke("companion_publish_begin", json!({"operationId":operation(),"size":bytes.len()})).await;
        assert_eq!(begun["ok"], true, "{begun}");
        let id = &begun["data"]["uploadId"];
        for (index, chunk) in bytes.chunks(8192).enumerate() {
            let reply = invoke("companion_publish_chunk", json!({"operationId":operation(),"uploadId":id,
                "offset":index*8192,"base64":STANDARD.encode(chunk)})).await;
            assert_eq!(reply["ok"], true, "{reply}");
        }
        id.clone()
    };
    let args = |id: &Value, host: &Value, ids: Value| json!({"operationId":operation(),"uploadId":id,
        "saveAsLatest":true,"selection":{"expectedHostToken":host["snapshotToken"],"companionIds":ids}});
    let decide = |args: &Value, proposal: &Value, approved| {
        let native = mcp_tools::native_client(&caller.client_key());
        let authority = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(
            caller.clone(), authority, args["operationId"].as_str().unwrap(),
            proposal["data"]["proposalId"].as_str().unwrap(), approved,
        );
    };
    let initial = inventory().await["data"]["host"].clone();
    let same = args(&upload().await, &initial, json!([]));
    let unchanged = commit(same.clone()).await;
    assert_eq!(unchanged["data"]["selectionCommitted"], true, "{unchanged}");
    assert_eq!(commit(same).await, unchanged);
    let before = inventory().await["data"]["host"].clone();
    let id = upload().await;
    let transfer = || args(&id, &before, json!([old]));
    let rejected = transfer();
    let pending = commit(rejected.clone()).await;
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(commit(rejected.clone()).await, pending);
    let mut switched = rejected.clone();
    switched["selection"]["companionIds"] = json!([]);
    assert_eq!(commit(switched).await["error"]["code"], "operation_conflict");
    decide(&rejected, &pending, false);
    decide(&rejected, &pending, true);
    assert_eq!(commit(rejected).await["error"]["code"], "approval_rejected");
    assert_eq!(inventory().await["data"]["host"], before);

    // Aborting a staged upload invalidates its proposal, even when the new
    // upload contains identical bytes, targets and expected host revision.
    let aborted = transfer();
    let prompt = commit(aborted.clone()).await;
    assert_eq!(prompt["data"]["state"], "awaiting-approval");
    assert_eq!(invoke("companion_publish_abort", json!({"operationId":operation(),"uploadId":id})).await["ok"], true);
    let fresh = upload().await;
    decide(&aborted, &prompt, true);
    assert_eq!(commit(aborted).await["ok"], false);
    assert_eq!(inventory().await["data"]["host"], before);
    let approved = args(&fresh, &before, json!([old]));
    let prompt = commit(approved.clone()).await;
    assert_eq!(prompt["data"]["state"], "awaiting-approval", "{prompt}");
    decide(&approved, &prompt, true);
    let saved = commit(approved.clone()).await;
    assert_eq!(saved["data"]["selectionCommitted"], true, "{saved}");
    assert_eq!(commit(approved).await, saved);
    let after = inventory().await["data"]["host"].clone();
    assert_eq!(after["instances"].as_array().unwrap().len(), 1);
    assert_eq!(after["instances"][0]["companionId"], old);
    assert_eq!(after["instances"][0]["instanceId"], instance);
    assert_ne!(after["instances"][0]["publicationHash"], initial_hash);

    let removal = args(&upload().await, &after, json!([]));
    let prompt = commit(removal.clone()).await;
    assert_eq!(prompt["data"]["state"], "awaiting-approval");
    assert_eq!(inventory().await["data"]["host"], after);
    let update = invoke("companion_update", json!({"operationId":operation(),"companionId":old,
        "expectedHostToken":after["snapshotToken"],"name":"Renamed"})).await;
    assert_eq!(update["ok"], true, "{update}");
    decide(&removal, &prompt, true);
    let state = invoke("operation_status", json!({"operationId":removal["operationId"]})).await;
    assert_eq!(state["data"]["state"], "stale", "{state}");
    let latest = inventory().await["data"]["host"].clone();
    assert_eq!(latest["instances"], after["instances"]);
    let removal = args(&upload().await, &latest, json!([]));
    let prompt = commit(removal.clone()).await;
    assert_eq!(prompt["data"]["state"], "awaiting-approval");
    decide(&removal, &prompt, true);
    assert_eq!(commit(removal).await["ok"], true);
    assert_eq!(inventory().await["data"]["host"]["instances"], json!([]));
    server.shutdown();
}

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
