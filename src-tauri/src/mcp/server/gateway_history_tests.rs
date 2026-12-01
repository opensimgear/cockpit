use super::*;

const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
const SERIAL: &str = "1234567890abcdefabcdef12";
const MODULE: &str = "0123456789abcdef0123456789abcdef";

fn history_row(id: &str, kind: &str) -> Value {
    json!({"id":id,"name":id,"type":kind,"role":"","presence":"offline",
        "hidden":false,"enabled":null,"owner":null,"capture":"unknown","status":"Disconnected",
        "diagnostics":[],"connections":[],"targets":[],"evidence":[],"references":[],
        "firstSeen":1,"lastSeen":2,"observedAt":2,"provider":"gateways","stale":true,
        "forget":{"allowed":true,"reason":"","effect":"Local history"}})
}

fn history() -> Value {
    let gateway_id = format!("gateway:{GATEWAY}");
    let child_id = format!("module:{GATEWAY}/{MODULE}");
    let mut gateway = history_row(&gateway_id, "gateway");
    gateway["targets"] = json!([{"kind":"gateway","id":GATEWAY}]);
    gateway["connections"] = json!([{"id":"gateway-usb","from":"host","to":gateway_id,"transport":"usb","current":false}]);

    let mut child = history_row(&child_id, "osg");
    child["targets"] = json!([{"kind":"module","id":MODULE,"gatewayId":GATEWAY}]);
    child["connections"] = json!([{"id":"module-can","from":gateway_id,"to":child_id,"transport":"can","current":false}]);
    child["evidence"] = json!([format!("route:{GATEWAY}/{MODULE}")]);
    child["references"] = json!([{"kind":"binding","id":"flight/radio","name":"Flight / radio"}]);

    let mut downstream = history_row("software:dependent", "integration");
    downstream["connections"] = json!([{"id":"dependent","from":child_id,"to":"software:dependent","transport":"software","current":false}]);

    let mut shared = history_row("resource:shared", "osg");
    shared["targets"] = json!([
        {"kind":"module","id":"fedcba9876543210fedcba9876543210","gatewayId":GATEWAY},
        {"kind":"usb","id":"usb-serial"}
    ]);
    shared["connections"] = json!([
        {"id":"shared-can","from":gateway_id,"to":"resource:shared","transport":"can","current":false},
        {"id":"shared-usb","from":"host","to":"resource:shared","transport":"usb","current":false}
    ]);
    shared["references"] = json!([{"kind":"binding","id":"flight/trim","name":"Flight / trim"}]);

    json!({"components":[gateway,child,downstream,shared],"forgotten":{}})
}

fn gateway_port() -> crate::transport::PortInfo {
    crate::transport::PortInfo {
        path: "COM7".into(), serial_number: Some(SERIAL.into()),
        vendor_id: Some("0483".into()), product_id: Some("5740".into()),
        manufacturer: Some("OpenSimGear".into()), friendly_name: Some("OpenSimGear CAN gateway".into()),
    }
}

#[test]
fn gateway_history_mcp_approval_rechecks_topology_and_replays_committed_tombstones() {
    let (manager, ports) = GatewayManager::mcp_test_manager_with_gateway_history();
    let manager = Arc::new(manager);
    let initial = history();
    let save_history = |revision| manager.request(json!({"command":"ui_preferences_save","key":"remembered",
        "clientId":"trusted-gateway-history-fixture","expectedRevision":revision,"value":initial.clone()}));
    assert_eq!(save_history(0)["ok"], true);
    let persisted = manager.ui_preferences.read("remembered").unwrap().value;

    let server = Server::open(manager.clone(), None);
    let credential = server.create_credential("Gateway history editor".into(), "write".into(), 0).unwrap();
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
    let client = mcp_tools::native_client(&format!("mcp-{}", principal.id));
    let authority = manager.mcp_approval_authorization(&client).unwrap();
    let request = |operation_id| json!({"id":format!("gateway:{GATEWAY}"),"expectedRevision":1,"operationId":operation_id});
    let decide = |args: &Value, proposal: &Value, approve| server.resolve_approval(
        principal.clone(), authority.clone(), args["operationId"].as_str().unwrap(),
        proposal["data"]["proposalId"].as_str().unwrap(), approve,
    );
    let status = |args: &Value| call("operation_status", json!({"operationId":args["operationId"]}));
    let preview = call("gateway_history_preview", json!({"id":format!("gateway:{GATEWAY}")}));
    assert_eq!(preview["ok"], true, "{preview}");
    assert_eq!(preview["data"]["eligible"], true);
    assert_eq!(preview["data"]["removedIds"], json!([
        format!("gateway:{GATEWAY}"),format!("module:{GATEWAY}/{MODULE}"),"software:dependent"
    ]));
    assert_eq!(preview["data"]["retainedIds"], json!(["resource:shared"]));

    let denied = request(uuid::Uuid::new_v4());
    let pending = call("gateway_history_remove", denied.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    decide(&denied, &pending, false);
    assert_eq!(status(&denied)["data"]["state"], "rejected");
    assert_eq!(manager.ui_preferences.read("remembered").unwrap().revision, 1);

    let stale = request(uuid::Uuid::new_v4());
    let pending = call("gateway_history_remove", stale.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    *ports.lock().unwrap() = Ok(vec![gateway_port()]);
    decide(&stale, &pending, true);
    assert_eq!(status(&stale)["data"]["state"], "stale");
    let unchanged = manager.ui_preferences.read("remembered").unwrap();
    assert_eq!(unchanged.revision, 1);
    assert_eq!(unchanged.value, persisted, "a reappearing gateway must prevent all tombstones");
    *ports.lock().unwrap() = Err("USB serial enumeration failed".into());
    let unknown = call("gateway_history_preview", json!({"id":format!("gateway:{GATEWAY}")}));
    assert_eq!(unknown["error"]["code"], "revision_conflict");
    assert_eq!(manager.ui_preferences.read("remembered").unwrap().revision, 1);

    *ports.lock().unwrap() = Ok(Vec::new());
    let approved = request(uuid::Uuid::new_v4());
    let pending = call("gateway_history_remove", approved.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    decide(&approved, &pending, true);
    let completed = status(&approved);
    assert_eq!(completed["data"]["state"], "completed", "{completed}");
    let receipt = &completed["data"]["result"]["data"];
    assert_eq!(receipt["removed"], true);
    assert_eq!(receipt["revision"], 2);
    assert_eq!(receipt["removedIds"], preview["data"]["removedIds"]);
    assert_eq!(call("gateway_history_remove", approved.clone()), completed["data"]["result"]);
    assert_eq!(manager.ui_preferences.read("remembered").unwrap().revision, 2);

    let saved = manager.ui_preferences.read("remembered").unwrap().value;
    assert_eq!(saved["components"].as_array().unwrap().len(), 1);
    let retained = &saved["components"][0];
    assert_eq!(retained["id"], "resource:shared");
    assert_eq!(retained["connections"].as_array().unwrap().len(), 1);
    assert_eq!(retained["connections"][0]["transport"], "usb");
    assert_eq!(retained["references"][0]["id"], "flight/trim");
    for id in receipt["removedIds"].as_array().unwrap() {
        assert_eq!(saved["forgotten"][id.as_str().unwrap()]["activityRecorded"], true);
    }
    server.shutdown();
}
