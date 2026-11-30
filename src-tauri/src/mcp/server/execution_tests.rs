use super::*;
use crate::{gateways::GatewayManager, mcp::SettingsUpdate};
use serde_json::json;

#[test]
fn native_calls_classify_approval_and_urgent_work_independently() {
    let delete = Invocation::new("profile_delete".into(), Default::default());
    assert!(delete.requires_write());
    assert!(!delete.is_urgent());

    let cancel = Invocation::new("operation_cancel".into(), Default::default());
    assert!(cancel.requires_write());
    assert!(cancel.is_urgent());

    let status = Invocation::new("operation_status".into(), Default::default());
    assert!(!status.requires_write());
    assert!(!status.is_urgent());
}

#[tokio::test]
async fn native_dispatch_rechecks_revoked_callers_before_invoking_tools() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server
        .create_credential("Native dispatch".into(), "write".into(), 0)
        .unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    server
        .configure(SettingsUpdate {
            expected_settings_revision: 1,
            enabled: true,
            port,
        })
        .unwrap();
    let generation = server.state.lock().unwrap().generation;
    let caller = server
        .authenticate(credential["token"].as_str().unwrap(), generation)
        .unwrap();
    let read = || Invocation::new("mcp_settings_get".into(), Default::default());
    assert_eq!(server.execute_tool(caller.clone(), read()).await["ok"], true);

    server.revoke_credential(&caller.id, 2).unwrap();
    let operation = Invocation::new(
        "profile_create".into(),
        json!({"operationId": uuid::Uuid::new_v4(), "name": "Revoked caller"})
            .as_object()
            .unwrap()
            .clone(),
    );
    assert_eq!(
        server.execute_tool(caller.clone(), operation).await["error"]["code"],
        "access_denied"
    );
    assert_eq!(
        server.execute_tool(caller, read()).await["error"]["code"],
        "access_denied"
    );
    server.shutdown();
}
