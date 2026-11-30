use super::*;

#[test]
fn companion_usb_forget_approval_requires_live_paired_evidence() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server
        .create_credential("USB operator".into(), "write".into(), 0)
        .unwrap();
    let token = credential["token"].as_str().unwrap();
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
    let call = |name, args| {
        rpc(
            &endpoint,
            token,
            "tools/call",
            json!({"name":name,"arguments":args}),
        )["result"]["structuredContent"]
            .clone()
    };
    let operation = uuid::Uuid::new_v4().to_string();
    let mut args = json!({"companionId":"missing-paired-companion","operationId":operation});
    let absent = call("companion_usb_forget", args.clone());
    assert_eq!(absent["ok"], false, "{absent}");
    assert_ne!(absent["error"]["code"], "approval_required", "{absent}");
    assert_eq!(
        call("operation_status", json!({"operationId":operation}))["error"]["code"],
        "operation_unknown"
    );
    args["confirmed"] = json!(true);
    assert_eq!(
        call("companion_usb_forget", args)["error"]["code"],
        "invalid_arguments"
    );
}
