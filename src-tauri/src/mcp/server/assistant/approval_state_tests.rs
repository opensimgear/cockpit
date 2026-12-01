use super::*;
use crate::{gateways::GatewayManager, mcp_tools::ApprovalAction};
use serde_json::{json, Value};
use std::sync::Arc;

fn tracked(request: Uuid, operation: Uuid) -> TrackedOperation {
    TrackedOperation {
        request_id: request,
        operation_id: operation,
    }
}

async fn profile(server: &Arc<Server>, run: &AssistantRun) -> Value {
    let reply = server
        .execute_assistant_tool(
            run,
            "profile_create".into(),
            json!({"operationId":Uuid::new_v4(),"name":Uuid::new_v4()})
                .as_object()
                .unwrap()
                .clone(),
        )
        .await;
    assert_eq!(reply["ok"], true, "{reply}");
    reply["data"]["document"].clone()
}

fn review(server: &Arc<Server>, run: &AssistantRun, document: &Value) -> (Uuid, String) {
    let caller: super::super::super::Caller = run.clone().into();
    let client = caller.client_key().into_owned();
    let authority = server
        .manager
        .mcp_approval_authorization(&crate::mcp_tools::native_client(&client))
        .unwrap();
    let operation = Uuid::new_v4();
    let (_, prompt) = server
        .tools
        .prepare_approval(
            &server.manager,
            &authority,
            ApprovalAction::ProfileDelete,
            &json!({"operationId":operation,
            "id":document["id"],"expectedRevision":document["revision"]}),
            &client,
        )
        .unwrap();
    let prompt = prompt.unwrap();
    let proposal = prompt.proposal.clone();
    server
        .show_approval_review(caller, authority, prompt, false, false)
        .unwrap();
    (operation, proposal)
}

#[tokio::test]
async fn trusted_pending_is_scoped_and_decision_receipt_survives_retirement() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_fixture_assistant(request).unwrap();
    let document = profile(&server, &run).await;
    let (operation, proposal) = review(&server, &run, &document);
    let state = server
        .assistant_approval_state(&[request], &[tracked(request, operation)])
        .unwrap();
    let pending = state.pending.unwrap();
    assert_eq!(pending.request_id, request);
    assert_eq!(pending.operation_id, operation.to_string());
    assert!(pending.title.contains("profile deletion"));
    assert!(pending.summary.contains(document["id"].as_str().unwrap()));
    assert_eq!(state.receipts[0].phase, "awaiting-approval");
    let encoded = serde_json::to_value(pending).unwrap();
    assert_eq!(encoded.as_object().unwrap().len(), 5);
    assert!(server
        .assistant_approval_state(&[Uuid::new_v4()], &[])
        .unwrap()
        .pending
        .is_none());

    server
        .decide_approval_review(&proposal, true, None)
        .unwrap();
    assert!(server
        .assistant_approval_state(&[request], &[])
        .unwrap()
        .pending
        .is_none());
    server.cancel_assistant(request);
    let next = Uuid::new_v4();
    server.begin_fixture_assistant(next).unwrap();
    let state = server
        .assistant_approval_state(
            &[request, next],
            &[tracked(next, operation), tracked(request, operation)],
        )
        .unwrap();
    assert_eq!(state.receipts.len(), 1);
    assert_eq!(state.receipts[0].request_id, request);
    assert_eq!(state.receipts[0].phase, "completed");
    server.shutdown();
}

#[tokio::test]
async fn cancelled_reviews_disappear_and_associations_are_bounded() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_fixture_assistant(request).unwrap();
    let document = profile(&server, &run).await;
    let (operation, _) = review(&server, &run, &document);
    assert!(server.begin_fixture_assistant(request).is_err());
    server.cancel_assistant(request);
    let state = server
        .assistant_approval_state(&[request], &[tracked(request, operation)])
        .unwrap();
    assert!(state.pending.is_none());
    assert_eq!(state.receipts[0].phase, "cancelled");
    for _ in 0..32 {
        server.begin_fixture_assistant(Uuid::new_v4()).unwrap();
    }
    assert_eq!(server.assistant_approval_runs.lock().unwrap().len(), 32);
    assert!(server
        .assistant_approval_state(&[request], &[tracked(request, operation)])
        .unwrap()
        .receipts
        .is_empty());
    assert!(server
        .assistant_approval_state(&vec![request; 13], &[])
        .is_err());
    let operations = (0..129)
        .map(|_| tracked(request, operation))
        .collect::<Vec<_>>();
    assert!(server.assistant_approval_state(&[], &operations).is_err());
    server.shutdown();
}

#[tokio::test]
async fn approval_execution_notification_can_read_the_executing_receipt() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_fixture_assistant(request).unwrap();
    let document = profile(&server, &run).await;
    let (operation, proposal) = review(&server, &run, &document);
    let caller: super::super::super::Caller = run.into();
    let client = caller.client_key();
    let authorization = server
        .manager
        .mcp_approval_authorization(&crate::mcp_tools::native_client(&client))
        .unwrap();
    let operations = [tracked(request, operation)];

    server.tools.decide_approval(
        &server.manager,
        authorization,
        &client,
        &operation.to_string(),
        &proposal,
        true,
        None,
        || {
            let state = server
                .assistant_approval_state(&[request], &operations)
                .unwrap();
            assert!(state.pending.is_none());
            assert_eq!(state.receipts[0].phase, "executing");
        },
        |_, _, _, _, _| unreachable!("profile deletion is not an integration change"),
    );
    let state = server
        .assistant_approval_state(&[request], &operations)
        .unwrap();
    assert_eq!(state.receipts[0].phase, "completed");
    server.shutdown();
}
