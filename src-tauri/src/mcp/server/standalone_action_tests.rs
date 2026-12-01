use super::*;

const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
const MODULE: &str = "1234567890abcdef1234567890abcdef";
const ACTION: &str = "relay.set_enabled";

#[test]
fn standalone_action_invoke_requires_approval_and_fences_route_and_unknown_outcomes() {
    let (manager, native, writes) = GatewayManager::mcp_test_manager_with_standalone_action();
    let server = Server::open(Arc::new(manager), None);
    let credential = server.create_credential("Standalone action fixture".into(), "write".into(), 0).unwrap();
    let token = credential["token"].as_str().unwrap();
    let reservation = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = reservation.local_addr().unwrap().port();
    drop(reservation);
    server.configure(SettingsUpdate { enabled: true, port, expected_settings_revision: 1 }).unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let call = |name, arguments| -> Value {
        tests::request(&endpoint, Some(token), json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":name,"arguments":arguments}})).unwrap().into_json::<Value>().unwrap()
            ["result"]["structuredContent"].clone()
    };
    let generation = server.state.lock().unwrap().generation;
    let principal = server.authenticate(token, generation).unwrap();
    let client = mcp_tools::native_client(&format!("mcp-{}", principal.id));
    let authority = server.manager.mcp_approval_authorization(&client).unwrap();
    let target = json!({"kind":"gateway","gatewayId":GATEWAY,"moduleId":MODULE});
    let discover = || call("device_actions_list", json!({"target":target}));
    let request = |catalogue: &Value, value: bool| json!({
        "target":target,
        "expectedRouteHash":catalogue["data"]["expectedRouteHash"],
        "expectedCatalogueRevision":catalogue["data"]["catalogueRevision"],
        "actionId":ACTION,"values":[value],"expectedActiveOwner":null,
        "operationId":uuid::Uuid::new_v4().to_string(),
    });
    let decide = |args: &Value, proposal: &Value, approved| server.resolve_approval(
        principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
        proposal["data"]["proposalId"].as_str().unwrap(), approved,
    );
    let status = |args: &Value| call("operation_status", json!({"operationId":args["operationId"]}));

    // A declined request never reaches the native invocation.
    let catalogue = discover();
    assert_eq!(catalogue["ok"], true, "{catalogue}");
    assert_eq!(catalogue["data"]["boot"], 7);
    assert_eq!(catalogue["data"]["actions"][0]["id"], ACTION);
    assert!(catalogue["data"].get("states").is_none());
    let denied = request(&catalogue, true);
    let pending = call("device_action_invoke", denied.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert!(writes.lock().unwrap().is_empty());
    decide(&denied, &pending, false);
    assert_eq!(status(&denied)["data"]["state"], "rejected");
    assert!(writes.lock().unwrap().is_empty());

    // Approval re-reads the native route and marks a changed fingerprint stale.
    let stale = request(&discover(), true);
    let pending = call("device_action_invoke", stale.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    native.lock().unwrap()["routeGeneration"] = json!(2);
    decide(&stale, &pending, true);
    let stale_result = status(&stale);
    assert_eq!(stale_result["data"]["state"], "stale", "{stale_result}");
    assert_eq!(stale_result["data"]["result"]["error"]["code"], "revision_conflict");
    assert!(writes.lock().unwrap().is_empty());

    // A fresh approval invokes once, returns applied readback, and operation replay is idempotent.
    let current = discover();
    let approved = request(&current, true);
    let pending = call("device_action_invoke", approved.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    decide(&approved, &pending, true);
    let completed = status(&approved);
    assert_eq!(completed["data"]["state"], "completed", "{completed}");
    assert_eq!(completed["data"]["result"]["data"]["actionId"], ACTION);
    assert_eq!(completed["data"]["result"]["data"]["values"], json!([true]));
    assert_eq!(writes.lock().unwrap().len(), 1);
    assert_eq!(writes.lock().unwrap()[0]["values"], json!([true]));
    assert_eq!(call("device_action_invoke", approved.clone()), completed["data"]["result"]);
    assert_eq!(writes.lock().unwrap().len(), 1);

    // A lost native acknowledgement is surfaced as uncertain and cannot be replayed as a second write.
    native.lock().unwrap()["uncertain"] = json!(true);
    let uncertain = request(&discover(), false);
    let pending = call("device_action_invoke", uncertain.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    decide(&uncertain, &pending, true);
    let outcome = status(&uncertain);
    assert_eq!(outcome["data"]["state"], "uncertain", "{outcome}");
    assert_eq!(outcome["data"]["result"]["error"]["code"], "outcome_uncertain");
    assert_eq!(writes.lock().unwrap().len(), 2);
    assert_eq!(call("device_action_invoke", uncertain), outcome["data"]["result"]);
    assert_eq!(writes.lock().unwrap().len(), 2);
    server.shutdown();
}
