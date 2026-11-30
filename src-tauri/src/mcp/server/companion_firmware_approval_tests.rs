use super::*;

#[test]
fn companion_firmware_approval_requires_an_observed_usb_candidate() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let writer = server
        .create_credential("Firmware operator".into(), "write".into(), 0)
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
    let operation = uuid::Uuid::new_v4().to_string();
    let mut args = json!({"operationId":operation, "port":"unobserved-test-companion",
        "profile":"waveshare-lcd7-s3"});
    let absent = call("companion_usb_flash", args.clone());
    assert_eq!(absent["ok"], false, "{absent}");
    assert_ne!(absent["error"]["code"], "approval_required", "{absent}");
    assert_eq!(
        call("operation_status", json!({"operationId":operation}))["error"]["code"],
        "operation_unknown"
    );
    args["confirmed"] = json!(true);
    assert_eq!(
        call("companion_usb_flash", args)["error"]["code"],
        "invalid_arguments"
    );
    let status = call("companion_usb_status", json!({}));
    assert_eq!(status["ok"], true, "{status}");
    assert!(status["data"]["usb"]["flashId"].is_null(), "{status}");
}
