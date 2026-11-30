use super::*;

#[test]
fn usb_reset_and_discard_use_approval_schema_and_native_preview() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let writer = server
        .create_credential("USB setup".into(), "write".into(), 0)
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
        let input = json!({
            "key":"missing","route":{},"action":action,
            "expectedActiveOwner":null,"operationId":operation,
        });
        let invalid = call("usb_module_config_change", input.clone());
        assert_eq!(invalid["error"]["code"], "invalid_arguments", "{invalid}");
        assert!(
            invalid["error"]["message"]
                .as_str()
                .unwrap()
                .contains("observed USB route"),
            "{invalid}"
        );

        let mut missing = input;
        missing["route"] = json!({"moduleId":"missing","serial":"missing","boot":1,
            "connectionGeneration":1,"configurationGeneration":1});
        let absent = call("usb_module_config_change", missing.clone());
        assert_eq!(absent["ok"], false, "{absent}");
        assert_ne!(absent["error"]["code"], "approval_required", "{absent}");
        let status = call("operation_status", json!({"operationId":operation}));
        assert_eq!(status["error"]["code"], "operation_unknown", "{status}");

        missing["confirmed"] = json!(true);
        let forged = call("usb_module_config_change", missing);
        assert_eq!(forged["error"]["code"], "invalid_arguments", "{forged}");
    }
}
