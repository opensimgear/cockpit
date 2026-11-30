use super::*;

#[test]
fn can_reset_and_discard_use_native_approval_preview() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let writer = server
        .create_credential("CAN setup".into(), "write".into(), 0)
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
    for action in ["reset", "discard"] {
        let operation = uuid::Uuid::new_v4().to_string();
        let mut args = json!({"gatewayId":"stm32:111111111111111111111111",
            "moduleId":"22222222222222222222222222222222", "action":action,
            "expectedActiveOwner":null,"operationId":operation});
        let absent = call("gateway_config_change", args.clone());
        assert_eq!(absent["error"]["code"], "revision_conflict", "{absent}");
        assert!(
            absent["error"]["message"]
                .as_str()
                .unwrap()
                .contains("gateway session"),
            "{absent}"
        );
        let status = call("operation_status", json!({"operationId":operation}));
        assert_eq!(status["error"]["code"], "operation_unknown", "{status}");
        args["confirmed"] = json!(true);
        let forged = call("gateway_config_change", args);
        assert_eq!(forged["error"]["code"], "invalid_arguments", "{forged}");
    }
}
