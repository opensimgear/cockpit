use super::*;
use super::execution::{ApprovalPolicy, Invocation};

fn history_row(id: &str) -> Value {
    json!({"id":id,"name":"Remembered controller","type":"controller","role":"","presence":"offline",
        "hidden":false,"enabled":null,"owner":null,"capture":"unknown","status":"Disconnected",
        "diagnostics":[],"connections":[],"targets":[],"evidence":[],"references":[],
        "firstSeen":1,"lastSeen":2,"observedAt":2,"provider":"controllers","stale":true,
        "forget":{"allowed":false,"reason":"Refresh first","effect":"Local history"}})
}

#[tokio::test]
async fn yolo_cleanup_cannot_revoke_companion_trust_without_desktop_review() {
    let (manager, companion) = GatewayManager::mcp_test_manager_with_offline_companion();
    let remembered = "history:unused-controller";
    let seeded = manager.request(json!({
        "command":"ui_preferences_save", "key":"remembered", "clientId":"trusted-history-fixture",
        "expectedRevision":0, "value":{"components":[history_row(remembered)],"forgotten":{}}
    }));
    assert_eq!(seeded["ok"], true, "{seeded}");
    let server = Server::open(Arc::new(manager), None);
    let run = server.start_assistant_run(RunProvider::ManagedAcp, 1).unwrap();
    let caller = Caller::Assistant(run);
    let invoke = |name: &str, args: Value| {
        let invocation = Invocation::new(name.into(), args.as_object().unwrap().clone());
        server.execute_tool(caller.clone(), invocation.with_approval(ApprovalPolicy::Automatic))
    };
    let inventory = || invoke("companion_inventory", json!({}));
    let cleanup = |args| invoke("devices_cleanup_apply", args);
    let preview = invoke("devices_cleanup_preview", json!({"targets":[
        {"kind":"remembered","id":remembered},
        {"kind":"companion","companionId":companion}
    ]})).await;
    assert_eq!(preview["ok"], true, "{preview}");
    let targets = &preview["data"]["targets"];
    assert_eq!(targets[0]["eligible"], true, "{preview}");
    assert_eq!(targets[1]["eligible"], true, "{preview}");
    let history_id = &targets[0]["id"];
    let trust_id = &targets[1]["id"];
    let selection = |ids| json!({
        "operationId":uuid::Uuid::new_v4(), "expectedActiveOwner":null, "selectedIds":ids,
        "previewId":preview["data"]["previewId"], "previewHash":preview["data"]["previewHash"]
    });
    let decide = |args: &Value, proposal: &Value, approved| {
        let native = mcp_tools::native_client(&caller.client_key());
        let authority = server.manager.mcp_approval_authorization(&native).unwrap();
        server.resolve_approval(
            caller.clone(), authority, args["operationId"].as_str().unwrap(),
            proposal["data"]["proposalId"].as_str().unwrap(), approved,
        );
    };
    let before = inventory().await["data"]["host"]["clients"].clone();
    assert_eq!(before[0]["companionId"], companion);
    let mixed = selection(json!([history_id, trust_id]));
    let pending = cleanup(mixed.clone()).await;
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(cleanup(mixed.clone()).await, pending);
    let mut changed = mixed.clone();
    changed["selectedIds"] = json!([history_id]);
    assert_eq!(cleanup(changed).await["error"]["code"], "operation_conflict");
    decide(&mixed, &pending, false);
    decide(&mixed, &pending, true);
    assert_eq!(cleanup(mixed).await["error"]["code"], "approval_rejected");
    assert_eq!(inventory().await["data"]["host"]["clients"], before);

    // Sharing a preview with a protected target must not change unrelated cleanup.
    let history = selection(json!([history_id]));
    let removed = cleanup(history.clone()).await;
    assert_eq!(removed["data"]["receipts"], json!([{"id":history_id,"state":"removed"}]), "{removed}");
    assert_eq!(cleanup(history).await, removed);
    let trust = selection(json!([trust_id]));
    let pending = cleanup(trust.clone()).await;
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(inventory().await["data"]["host"]["clients"], before);
    decide(&trust, &pending, true);
    let approved = cleanup(trust.clone()).await;
    assert_eq!(approved["data"]["receipts"], json!([{"id":trust_id,"state":"removed"}]), "{approved}");
    assert_eq!(cleanup(trust).await, approved);
    assert_eq!(inventory().await["data"]["host"]["clients"], json!([]));
    server.shutdown();
}

#[test]
fn device_history_removal_requires_approval_and_rechecks_storage_revision() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let row = || json!({"components":[history_row("history:selected"), history_row("history:retain")],"forgotten":{}});
    let portal_save = |expected| manager.request(json!({"command":"ui_preferences_save","key":"remembered",
        "clientId":"trusted-history-fixture","expectedRevision":expected,"value":row()}));
    assert_eq!(portal_save(0)["ok"], true);
    let direct = manager.mcp_request(json!({"command":"ui_preferences_save","key":"remembered",
        "clientId":"history-mcp-fixture","expectedRevision":1,"value":null}));
    assert!(direct["error"].as_str().unwrap().contains("approved device history"), "{direct}");
    let direct = manager.mcp_request(json!({"command":"device_history_remove","id":"history:selected",
        "clientId":"history-mcp-fixture","expectedRevision":1}));
    assert!(direct["error"].as_str().unwrap().contains("desktop approval"), "{direct}");

    let server = Server::open(manager.clone(), None);
    let credential = server.create_credential("History editor".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server.configure(SettingsUpdate { enabled:true, port, expected_settings_revision:1 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| -> Value {
        tests::request(&endpoint, Some(token), json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}})).unwrap().into_json::<Value>().unwrap()
            ["result"]["structuredContent"].clone()
    };
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let authority = manager.mcp_approval_authorization(&mcp_tools::native_client(&format!("mcp-{}", principal.id))).unwrap();
    let request = |revision| json!({"id":"history:selected","expectedRevision":revision,"operationId":uuid::Uuid::new_v4()});
    let decide = |args: &Value, proposal: &Value, approve| server.resolve_approval(
        principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
        proposal["data"]["proposalId"].as_str().unwrap(), approve,
    );
    let status = |args: &Value| call("operation_status", json!({"operationId":args["operationId"]}));
    let preview = || call("device_history_preview", json!({"id":"history:selected"}));
    assert_eq!(preview()["data"]["revision"], 1);

    let denied = request(1);
    let proposal = call("device_history_remove", denied.clone());
    assert_eq!(proposal["data"]["state"], "awaiting-approval", "{proposal}");
    decide(&denied, &proposal, false);
    assert_eq!(preview()["data"]["revision"], 1);
    assert_eq!(status(&denied)["data"]["state"], "rejected");

    let stale = request(1);
    let proposal = call("device_history_remove", stale.clone());
    assert_eq!(portal_save(1)["ok"], true);
    decide(&stale, &proposal, true);
    assert_eq!(status(&stale)["data"]["state"], "stale");

    let approved = request(2);
    let proposal = call("device_history_remove", approved.clone());
    assert_eq!(proposal["data"]["state"], "awaiting-approval", "{proposal}");
    decide(&approved, &proposal, true);
    let result = status(&approved);
    assert_eq!(result["data"]["state"], "completed", "{result}");
    assert_eq!(result["data"]["result"]["data"], json!({"id":"history:selected","removed":true,"revision":3}));
    assert_eq!(call("device_history_remove", approved), result["data"]["result"]);
    let current = manager.ui_preferences.read("remembered").unwrap().value;
    assert_eq!(current["components"].as_array().unwrap().len(), 1);
    assert_eq!(current["components"][0]["id"], "history:retain");
    assert_eq!(current["forgotten"]["history:selected"]["sawAbsent"], true);
    server.shutdown();
}
