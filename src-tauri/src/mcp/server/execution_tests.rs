use super::*;
use crate::{
    gateways::GatewayManager,
    mcp::{RunProvider, SettingsUpdate},
};
use serde_json::{json, Map};

fn arguments(value: Value) -> Map<String, Value> {
    let Value::Object(arguments) = value else {
        panic!("Tool arguments must be an object");
    };
    arguments
}

#[tokio::test]
async fn stopped_run_keeps_receipts_and_releases_capacity_for_new_turns() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let first = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let saved = uuid::Uuid::new_v4();
    let create = server.execute_assistant_tool(&first, "profile_create".into(), arguments(json!({
        "operationId": saved, "name": "Receipt fixture"
    }))).await;
    assert_eq!(create["ok"], true, "{create}");
    let document = &create["data"]["document"];
    let removed = uuid::Uuid::new_v4();
    let delete = server.execute_assistant_tool(&first, "profile_delete".into(), arguments(json!({
        "operationId": removed, "id": document["id"], "expectedRevision": document["revision"]
    }))).await;
    assert_eq!(delete["data"]["state"], "awaiting-approval", "{delete}");

    server.retire_assistant_run(&first);
    for turn in 2..20 {
        let run = server.start_assistant_run(RunProvider::ManagedAcp, turn).unwrap();
        let here = server.execute_assistant_tool(&run, "profile_create".into(), arguments(json!({
            "operationId": uuid::Uuid::new_v4(), "name": format!("Receipt fixture {turn}")
        }))).await;
        assert_eq!(here["ok"], true, "{here}");
        assert!(server.assistant_operation_receipt(&run, saved).is_none());
    }

    use crate::mcp_tools::OperationPhase;
    let committed = server.assistant_operation_receipt(&first, saved).unwrap();
    assert_eq!(committed.phase, OperationPhase::Completed);
    let cancelled = server.assistant_operation_receipt(&first, removed).unwrap();
    assert_eq!(cancelled.phase, OperationPhase::Cancelled);
    assert_eq!(cancelled.proposal_id.unwrap().to_string(), delete["data"]["proposalId"]);
    server.shutdown();
}

#[tokio::test]
async fn assistant_run_uses_desktop_approval_without_http_and_cannot_replay_after_switch() {
    let root = crate::test_directory();
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(root.path().join("mcp-v1.json")),
    );
    let call = |name: &str, args: Value| {
        Invocation::new(name.into(), arguments(args))
    };
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let create = server.execute_assistant_tool(&run, "profile_create".into(), arguments(json!({
        "operationId": uuid::Uuid::new_v4(), "name": "Assistant fixture"
    }))).await;
    assert_eq!(create["ok"], true, "{create}");
    let document = &create["data"]["document"];
    let operation = uuid::Uuid::new_v4().to_string();
    let args = json!({
        "id": document["id"], "expectedRevision": document["revision"], "operationId": operation
    });
    let proposal = server.execute_tool(run.clone().into(), call("profile_delete", args.clone())).await;
    assert_eq!(proposal["data"]["state"], "awaiting-approval", "{proposal}");
    let caller: Caller = run.clone().into();
    let authority = server.manager.mcp_approval_authorization(
        &mcp_tools::native_client(&caller.client_key())
    ).unwrap();

    let replacement = server.start_assistant_run(RunProvider::ManagedAcp, 2).unwrap();
    server.retire_assistant_run(&run);
    server.resolve_approval_with_password(
        caller.clone(), authority, &operation, proposal["data"]["proposalId"].as_str().unwrap(), true, None
    );
    assert_eq!(
        server.execute_tool(caller, call("profile_delete", args.clone())).await["error"]["code"],
        "access_denied"
    );
    let hidden = server.execute_tool(replacement.clone().into(), call("operation_status", json!({
        "operationId": operation
    }))).await;
    assert_eq!(hidden["error"]["code"], "operation_unknown", "{hidden}");
    let profile = call("profile_get", json!({"id":document["id"]}));
    assert_eq!(server.execute_tool(replacement.clone().into(), profile).await["ok"], true);
    let reserved = mcp_tools::native_client(&Caller::from(run).client_key());
    assert!(server.manager.mcp_approval_authorization(&reserved).is_err());
    let rejected = server.manager.mcp_request(json!({
        "command": "profile_create", "clientId": reserved, "name": "Retired run"
    }));
    assert_eq!(rejected["ok"], false, "{rejected}");

    server.retire_assistant_run(&replacement);
    let stopped = server.execute_assistant_tool(&replacement, "profile_list".into(), Map::new()).await;
    assert_eq!(stopped["error"]["code"], "access_denied");
    server.shutdown();
    assert!(server.start_assistant_run(RunProvider::Embedded, 3).is_err());
}

#[tokio::test]
async fn managed_agent_can_request_credential_approval_without_receiving_token() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server.start_assistant_run(RunProvider::ManagedAcp, 1).unwrap();
    let caller: Caller = run.clone().into();
    let client = mcp_tools::native_client(&caller.client_key());
    let authority = server.manager.mcp_approval_authorization(&client).unwrap();
    let operation = uuid::Uuid::new_v4().to_string();
    let args = arguments(json!({
        "name": "Approved reader", "scope": "read", "expectedSettingsRevision": 0,
        "operationId": operation
    }));
    let pending = server.execute_assistant_tool(&run, "mcp_credential_create".into(), args.clone()).await;
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert_eq!(server.status()["settingsRevision"], 0);

    server.resolve_approval(
        caller, authority, &operation, pending["data"]["proposalId"].as_str().unwrap(), true
    );
    let reply = server.execute_assistant_tool(&run, "mcp_credential_create".into(), args).await;
    assert_eq!(reply["data"]["tokenDelivery"], "desktop", "{reply}");
    assert!(reply["data"].get("token").is_none());
    let id = reply["data"]["credential"]["id"].as_str().unwrap();
    assert_eq!(server.desktop_status()["approvedTokenId"], id);
    let desktop = server.take_approved_token(id).unwrap();
    assert!(desktop["token"].as_str().unwrap().starts_with("osg_mcp_"));
    server.shutdown();
}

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
async fn automatic_approval_is_restricted_to_the_native_managed_assistant() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let credential = server
        .create_credential("External approval boundary".into(), "write".into(), 0)
        .unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    server
        .configure(SettingsUpdate {
            expected_settings_revision: 1,
            enabled: true,
            port,
        })
        .unwrap();
    let generation = server.state.lock().unwrap().generation;
    let principal = server
        .authenticate(credential["token"].as_str().unwrap(), generation)
        .unwrap();
    let run = server
        .start_assistant_run(RunProvider::ManagedAcp, 1)
        .unwrap();
    let created = server
        .execute_assistant_tool(
            &run,
            "profile_create".into(),
            arguments(json!({
                "operationId":uuid::Uuid::new_v4(),"name":"External approval target"
            })),
        )
        .await;
    let document = &created["data"]["document"];
    let delete = |automatic| {
        Invocation::new("profile_delete".into(), arguments(json!({
        "operationId":uuid::Uuid::new_v4(),"id":document["id"],"expectedRevision":document["revision"]
    }))).with_approval(if automatic { ApprovalPolicy::Automatic } else { ApprovalPolicy::Native })
    };
    let external = server.execute_tool(principal.into(), delete(true)).await;
    assert_eq!(external["data"]["state"], "awaiting-approval", "{external}");
    let ordinary = server.execute_tool(run.clone().into(), delete(false)).await;
    assert_eq!(ordinary["data"]["state"], "awaiting-approval", "{ordinary}");
    let legacy = server
        .start_assistant_run(RunProvider::Embedded, 2)
        .unwrap();
    let embedded = server.execute_tool(legacy.into(), delete(true)).await;
    assert_eq!(embedded["data"]["state"], "awaiting-approval", "{embedded}");
    server.shutdown();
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
    assert_eq!(server.execute_tool(caller.clone().into(), read()).await["ok"], true);

    server.revoke_credential(&caller.id, 2).unwrap();
    let operation = Invocation::new(
        "profile_create".into(),
        json!({"operationId": uuid::Uuid::new_v4(), "name": "Revoked caller"})
            .as_object()
            .unwrap()
            .clone(),
    );
    assert_eq!(
        server.execute_tool(caller.clone().into(), operation).await["error"]["code"],
        "access_denied"
    );
    assert_eq!(
        server.execute_tool(caller.into(), read()).await["error"]["code"],
        "access_denied"
    );
    server.shutdown();
}
