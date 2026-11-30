use super::*;

#[test]
fn process_monitor_approval_requires_a_native_observed_process() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server
        .create_credential("Monitor operator".into(), "write".into(), 0)
        .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    drop(listener);
    server
        .configure(SettingsUpdate {
            enabled: true,
            port,
            expected_settings_revision: 1,
        })
        .unwrap();
    let endpoint = format!("http://127.0.0.1:{port}/mcp");
    let token = credential["token"].as_str().unwrap();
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
    let mut args = json!({"gameId":"x-plane-12","operationId":operation});
    let unavailable = call("game_process_monitor_enable", args.clone());
    assert_eq!(unavailable["ok"], false, "{unavailable}");
    assert!(
        unavailable["error"]["message"]
            .as_str()
            .is_some_and(|s| s.contains("native Windows Cockpit")),
        "{unavailable}"
    );
    assert_eq!(
        call("operation_status", json!({"operationId":operation}))["error"]["code"],
        "operation_unknown"
    );
    args["confirmed"] = json!(true);
    assert_eq!(
        call("game_process_monitor_enable", args)["error"]["code"],
        "invalid_arguments"
    );
}
