use super::*;
use std::sync::atomic::Ordering;

#[test]
fn gateway_module_forget_desktop_approval_denial_stale_success_and_replay() {
    let (manager, roster, writes) = GatewayManager::mcp_test_manager_with_gateway_module_forget();
    let server = Server::open(Arc::new(manager), None);
    let credential = server.create_credential("CAN cleanup".into(), "write".into(), 0).unwrap();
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
    let target = json!({"gatewayId":"stm32:1234567890abcdefabcdef12","moduleId":"1234567890abcdef1234567890abcdef"});
    let preview = || call("gateway_module_forget_preview", target.clone());
    let request = |evidence: &Value| json!({"gatewayId":target["gatewayId"],"moduleId":target["moduleId"],
        "expectedRosterHash":evidence["data"]["expectedRosterHash"],"expectedActiveOwner":null,
        "operationId":uuid::Uuid::new_v4()});
    let decide = |args: &Value, proposal: &Value, approved| server.resolve_approval(
        principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
        proposal["data"]["proposalId"].as_str().unwrap(), approved,
    );
    let status = |args: &Value| call("operation_status", json!({"operationId":args["operationId"]}));

    let evidence = preview();
    assert_eq!(evidence["ok"], true, "{evidence}");
    assert_eq!(evidence["data"]["eligible"], true);
    assert_eq!(evidence["data"]["profileReferences"], json!([]));
    let denied = request(&evidence);
    let pending = call("gateway_module_forget", denied.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(call("gateway_module_forget", denied.clone()), pending);
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    decide(&denied, &pending, false);
    assert_eq!(status(&denied)["data"]["state"], "rejected");
    assert_eq!(preview(), evidence);
    assert_eq!(writes.load(Ordering::SeqCst), 0);

    let stale = request(&evidence);
    let pending = call("gateway_module_forget", stale.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    roster.lock().unwrap()["revision"] = json!(2);
    decide(&stale, &pending, true);
    let stale_status = status(&stale);
    assert_eq!(stale_status["data"]["state"], "stale", "{stale_status}");
    assert_eq!(stale_status["data"]["result"]["error"]["code"], "revision_conflict");
    assert_eq!(call("gateway_module_forget", stale), stale_status["data"]["result"]);
    assert_eq!(writes.load(Ordering::SeqCst), 0);

    let approved = request(&preview());
    let pending = call("gateway_module_forget", approved.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    decide(&approved, &pending, true);
    let completed = status(&approved);
    assert_eq!(completed["data"]["state"], "completed", "{completed}");
    assert_eq!(completed["data"]["result"]["data"], json!({"gatewayId":target["gatewayId"],
        "moduleId":target["moduleId"],"forgotten":true}));
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(roster.lock().unwrap()["forgotten"], true);
    assert_eq!(call("gateway_module_forget", approved.clone()), completed["data"]["result"]);
    decide(&approved, &pending, true);
    assert_eq!(writes.load(Ordering::SeqCst), 1);
    assert_eq!(preview()["ok"], false);
    server.shutdown();
}
