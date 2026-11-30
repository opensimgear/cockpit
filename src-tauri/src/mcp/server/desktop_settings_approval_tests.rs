use super::*;

#[test]
fn desktop_settings_approval_requires_native_cockpit() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let writer = server
        .create_credential("Desktop operator".into(), "write".into(), 0)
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
    let call = |name, args| {
        rpc(
            &endpoint,
            token,
            "tools/call",
            json!({"name":name,"arguments":args}),
        )["result"]["structuredContent"]
            .clone()
    };
    let read = || call("local_settings_get", json!({"scope":"desktop"}));
    let before = read();
    assert_eq!(before["ok"], true, "{before}");
    let operation = uuid::Uuid::new_v4().to_string();
    let mut args = json!({"scope":"desktop","operationId":operation,
        "expectedSettingsRevision":before["data"]["revision"],
        "expectedActiveOwner":before["data"]["profileSession"]["owner"],
        "settings":{"enabled":true,"scope":{"kind":"desktop-wide"}}});
    let unavailable = call("local_settings_save", args.clone());
    assert_eq!(unavailable["ok"], false, "{unavailable}");
    assert!(
        unavailable["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("native") && message.contains("Cockpit")),
        "{unavailable}"
    );
    assert_eq!(
        call("operation_status", json!({"operationId":operation}))["error"]["code"],
        "operation_unknown"
    );
    args["confirmed"] = json!(true);
    assert_eq!(
        call("local_settings_save", args)["error"]["code"],
        "invalid_arguments"
    );
    assert_eq!(read(), before);
}
