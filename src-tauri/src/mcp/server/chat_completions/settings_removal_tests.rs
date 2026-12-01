use super::*;
use crate::{
    gateways::GatewayManager,
    mcp::{mcp_tools, Caller, RunProvider, SettingsUpdate},
};
use serde_json::json;
use std::{net::TcpListener, time::Instant};
use uuid::Uuid;

fn authenticated_writer(server: &Arc<Server>) -> Caller {
    let writer = server
        .create_credential("Provider test".into(), "write".into(), 0)
        .unwrap();
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    drop(socket);
    server
        .configure(SettingsUpdate {
            enabled: true,
            port,
            expected_settings_revision: 1,
        })
        .unwrap();
    let generation = server.state.lock().unwrap().generation;
    server
        .authenticate(writer["token"].as_str().unwrap(), generation)
        .unwrap()
        .into()
}

#[test]
fn approved_removal_cannot_delete_a_replacement_or_pass_its_deadline() {
    let _test_control = TEST_CONTROL.lock().unwrap();
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(path.clone()),
    );
    *server.chat_completions_settings.lock().unwrap() =
        store(&path, Arc::new(FixtureSealer::default()));
    server
        .chat_completions_settings
        .lock()
        .unwrap()
        .save(0, &record())
        .unwrap();

    let caller = authenticated_writer(&server);
    let args = json!({"expectedRevision":1,"operationId":Uuid::new_v4()});
    let action =
        mcp_tools::ApprovalAction::for_call("assistant_api_connection_remove", &args).unwrap();

    let embedded = server.start_assistant_run(RunProvider::ApiKey, 1).unwrap();
    let denied = server.request_approval(embedded.into(), action, args.clone());
    assert_eq!(denied["error"]["code"], "access_denied");

    let pending = server.request_approval(caller.clone(), action, args.clone());
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    let mut next = record();
    next.model = "replacement-model".into();
    let replacement = server
        .chat_completions_settings
        .lock()
        .unwrap()
        .save(1, &next)
        .unwrap();

    let client = caller.client_key().into_owned();
    let authorization = server
        .manager
        .mcp_approval_authorization(&mcp_tools::native_client(&client))
        .unwrap();
    server.resolve_approval(
        caller,
        authorization,
        args["operationId"].as_str().unwrap(),
        pending["data"]["proposalId"].as_str().unwrap(),
        true,
    );
    let receipt = server.tools.call(
        "operation_status",
        json!({"operationId":args["operationId"]}),
        &client,
    );
    assert_eq!(receipt["data"]["state"], "stale", "{receipt}");
    assert_eq!(server.chat_completions_settings().unwrap(), replacement);

    let expired = server
        .remove_chat_completions_settings_before(2, Some(Instant::now()), || Ok(()))
        .unwrap_err();
    assert!(expired.contains("expired"));
    assert_eq!(server.chat_completions_settings().unwrap(), replacement);
    server.shutdown();
}

#[test]
fn enrollment_requires_local_key_and_stale_review_sends_no_request() {
    let _test_control = TEST_CONTROL.lock().unwrap();
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(path.clone()),
    );
    *server.chat_completions_settings.lock().unwrap() =
        store(&path, Arc::new(FixtureSealer::default()));
    let caller = authenticated_writer(&server);
    let client = caller.client_key().into_owned();
    let authorization = server
        .manager
        .mcp_approval_authorization(&mcp_tools::native_client(&client))
        .unwrap();
    let destination = TcpListener::bind("127.0.0.1:0").unwrap();
    destination.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}/before/../v1", destination.local_addr().unwrap());
    let args = json!({"expectedRevision":0,"endpoint":endpoint,"model":"model","operationId":Uuid::new_v4()});
    let action =
        mcp_tools::ApprovalAction::for_call("assistant_api_connection_enroll", &args).unwrap();
    let (_, review) = server
        .tools
        .prepare_approval(&server.manager, &authorization, action, &args, &client)
        .unwrap();
    let review = review.unwrap();
    assert!(review.name.contains(&format!(
        "http://{}/v1/chat/completions",
        destination.local_addr().unwrap()
    )));
    let proposal_id = review.proposal.clone();
    server
        .show_approval_review(caller, authorization, review, true)
        .unwrap();
    assert!(server
        .decide_approval_review(&proposal_id, true, None)
        .is_err());
    assert!(server
        .decide_approval_review(&proposal_id, true, Some("bad secret".into()))
        .is_err());

    let replacement = server
        .chat_completions_settings
        .lock()
        .unwrap()
        .save(0, &record())
        .unwrap();
    server
        .decide_approval_review(&proposal_id, true, Some(FIXTURE_KEY.into()))
        .unwrap();
    let receipt = server.tools.call(
        "operation_status",
        json!({"operationId":args["operationId"]}),
        &client,
    );
    assert_eq!(receipt["data"]["state"], "stale", "{receipt}");
    assert_eq!(server.chat_completions_settings().unwrap(), replacement);
    assert_eq!(
        destination.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    server.shutdown();
}
