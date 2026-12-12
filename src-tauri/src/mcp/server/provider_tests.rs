use super::*;
use super::super::execution::ApprovalPolicy;
use crate::{gateways::GatewayManager, mcp::RunProvider};
use serde_json::json;

fn call(id: &str, name: &str, arguments: Value) -> ProviderToolCall {
    ProviderToolCall {
        call_id: id.into(),
        name: name.into(),
        arguments: arguments.as_object().unwrap().clone(),
    }
}

#[tokio::test]
async fn desktop_yolo_cannot_grant_pairing_or_credentials_even_on_replay() {
    let (manager, request_id, companion_id) =
        GatewayManager::mcp_test_manager_with_pending_companion();
    let server = Server::open(Arc::new(manager), None);
    let run = server.start_assistant_run(RunProvider::ManagedAcp, 1).unwrap();
    let caller = Caller::Assistant(run.clone());
    let native = mcp_tools::native_client(&caller.client_key());
    let args = [
        ("companion_approve", json!({
            "operationId":Uuid::new_v4(), "requestId":request_id, "companionId":companion_id
        })),
        ("mcp_credential_create", json!({
            "operationId":Uuid::new_v4(), "name":"New writer", "scope":"write",
            "expectedSettingsRevision":0
        })),
    ];
    for (name, args) in args {
        let invoke = |id: &str| server.call_assistant_provider_with_approval(
            &run,
            call(&format!("{id}-{name}"), name, args.clone()),
            ApprovalPolicy::Automatic,
        );
        let proposal = invoke("propose").await.unwrap().result;
        assert_eq!(proposal["data"]["state"], "awaiting-approval", "{proposal}");
        assert_eq!(invoke("replay").await.unwrap().result, proposal);
        let authority = server.manager.mcp_approval_authorization(&native).unwrap();
        let operation = args["operationId"].as_str().unwrap();
        let cancelled = server.call_assistant_provider(
            &run,
            call(&format!("cancel-{name}"), "operation_cancel", json!({"operationId":operation})),
        ).await.unwrap().result;
        assert_eq!(cancelled["data"]["state"], "cancelled", "{cancelled}");
        server.resolve_approval(
            caller.clone(), authority, operation, proposal["data"]["proposalId"].as_str().unwrap(), true,
        );
        let late = invoke("late").await.unwrap().result;
        assert_eq!(late["error"]["code"], "approval_cancelled", "{late}");
    }

    let inventory = server.call_assistant_provider(
        &run, call("readback", "companion_inventory", json!({})),
    ).await.unwrap().result;
    assert_eq!(inventory["data"]["host"]["clients"], json!([]), "{inventory}");
    assert_eq!(inventory["data"]["host"]["pending"][0]["requestId"], request_id);
    assert_eq!(server.status()["credentials"], json!([]));
    assert_eq!(server.status()["settingsRevision"], 0);
    server.shutdown();
}

#[tokio::test]
async fn desktop_yolo_resolves_protected_calls_and_preserves_receipts_and_revisions() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server
        .start_assistant_run(RunProvider::ManagedAcp, 1)
        .unwrap();
    let created = server
        .call_assistant_provider(
            &run,
            call(
                "create",
                "profile_create",
                json!({
                    "operationId":uuid::Uuid::new_v4(),"name":"Yolo protected target"
                }),
            ),
        )
        .await
        .unwrap()
        .result;
    assert_eq!(created["ok"], true, "{created}");
    let document = &created["data"]["document"];
    let args = json!({"operationId":uuid::Uuid::new_v4(),"id":document["id"],"expectedRevision":document["revision"]});
    let mut stale = args.clone();
    stale["operationId"] = json!(uuid::Uuid::new_v4());
    stale["expectedRevision"] = json!(document["revision"].as_u64().unwrap() + 1);
    let rejected = server
        .call_assistant_provider_with_approval(&run, call("stale", "profile_delete", stale), ApprovalPolicy::Automatic)
        .await
        .unwrap()
        .result;
    assert_eq!(rejected["error"]["code"], "revision_conflict", "{rejected}");
    let deleted = server
        .call_assistant_provider_with_approval(
            &run,
            call("delete", "profile_delete", args.clone()),
            ApprovalPolicy::Automatic,
        )
        .await
        .unwrap()
        .result;
    assert_eq!(deleted["ok"], true, "{deleted}");
    assert!(server.approval_review.lock().unwrap().is_none());
    let replayed = server
        .call_assistant_provider_with_approval(
            &run,
            call("replay", "profile_delete", args.clone()),
            ApprovalPolicy::Automatic,
        )
        .await
        .unwrap()
        .result;
    assert_eq!(deleted, replayed);
    let receipt = server
        .call_assistant_provider(
            &run,
            call(
                "receipt",
                "operation_status",
                json!({"operationId":args["operationId"]}),
            ),
        )
        .await
        .unwrap()
        .result;
    assert_eq!(receipt["data"]["state"], "completed", "{receipt}");
    let missing = server
        .call_assistant_provider(
            &run,
            call("readback", "profile_get", json!({"id":document["id"]})),
        )
        .await
        .unwrap()
        .result;
    assert_eq!(missing["ok"], false, "{missing}");
    server.retire_assistant_run(&run);
    assert_eq!(
        server
            .call_assistant_provider_with_approval(
                &run,
                call("retired", "profile_delete", args),
                ApprovalPolicy::Automatic
            )
            .await
            .unwrap_err(),
        ProviderToolError::Retired
    );
    server.shutdown();
}

#[test]
fn assistant_catalogue_pages_reach_every_callable_native_schema() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server
        .start_assistant_run(RunProvider::Embedded, 1)
        .unwrap();
    let operator_tools = ["assistant_provider_select", "assistant_models_get", "assistant_models_save"];
    let mut expected = mcp_tools::catalogue();
    for name in operator_tools {
        assert!(expected.iter().any(|tool| tool["name"] == name));
        assert_eq!(
            server.assistant_tool_definition(&run, name).unwrap_err(),
            ProviderToolError::UnknownTool
        );
    }
    expected.retain(|tool| !operator_tools.contains(&tool["name"].as_str().unwrap()));
    expected.sort_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
    let mut discovered = Vec::new();
    let mut offset = 0;
    loop {
        let page = server.assistant_tool_catalogue(&run, "", offset).unwrap();
        assert!(page.tools.len() <= TOOL_PAGE_SIZE);
        assert!(serde_json::to_vec(&page).unwrap().len() <= 16_384);
        for item in page.tools {
            let schema = server.assistant_tool_definition(&run, &item.name).unwrap();
            assert!(schema["description"]
                .as_str()
                .unwrap()
                .starts_with(&item.description));
            assert_eq!(
                item.read_only,
                schema["annotations"]["readOnlyHint"] == true
            );
            discovered.push(schema);
        }
        let Some(next) = page.next_offset else {
            break;
        };
        assert!(next > offset);
        offset = next;
    }
    assert_eq!(discovered, expected);
    assert!(server
        .assistant_tool_catalogue(&run, "profile_", 0)
        .unwrap()
        .tools
        .iter()
        .all(|tool| tool.name.starts_with("profile_")));
    assert!(server
        .assistant_tool_definition(&run, "wrong_name")
        .is_err());
    assert_eq!(
        server
            .assistant_tool_catalogue(&run, "Not a prefix", 0)
            .unwrap_err(),
        ProviderToolError::InvalidCatalogueQuery
    );
    assert_eq!(
        server
            .assistant_tool_catalogue(&run, "", usize::MAX)
            .unwrap_err(),
        ProviderToolError::InvalidCatalogueQuery
    );
    assert!(server
        .assistant_tool_catalogue(&run, "unknown_prefix", 0)
        .unwrap()
        .tools
        .is_empty());
    assert_eq!(
        server.assistant_tool_definition(&run, "").unwrap_err(),
        ProviderToolError::InvalidCatalogueQuery
    );
    server.retire_assistant_run(&run);
    assert_eq!(
        server.assistant_tool_catalogue(&run, "", 0).unwrap_err(),
        ProviderToolError::Retired
    );
    server.shutdown();
}

#[tokio::test]
async fn provider_callbacks_cannot_invoke_operator_only_assistant_management() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    for (generation, provider) in [RunProvider::Embedded, RunProvider::ManagedAcp]
        .into_iter()
        .enumerate()
    {
        let run = server
            .start_assistant_run(provider, generation as u64 + 1)
            .unwrap();
        let request =
            json!({"operationId":uuid::Uuid::new_v4(),"expectedRevision":0,"provider":"acpClaude"});
        let denied = server
            .call_assistant_provider(&run, call("select", "assistant_provider_select", request))
            .await
            .unwrap();
        assert_eq!(denied.result["error"]["code"], "access_denied");
        let current = server
            .call_assistant_provider(&run, call("status", "assistant_provider_get", json!({})))
            .await
            .unwrap();
        assert_eq!(current.result["data"]["provider"], "off");
        let disabled = server.call_assistant_provider(&run, call("turn", "assistant_turn_start",
            json!({"operationId":uuid::Uuid::new_v4(),"selectionRevision":0,"expectedRevision":0,"prompt":"fixture"}))).await.unwrap();
        assert_eq!(disabled.result["error"]["code"], "unknown_tool");
    }
    server.shutdown();
}

#[tokio::test]
async fn provider_callbacks_preserve_identity_and_cannot_repeat_a_write() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server
        .start_assistant_run(RunProvider::ManagedAcp, 11)
        .unwrap();
    assert_eq!(
        server
            .call_assistant_provider(&run, call("malformed\n", "profile_stop", json!({})))
            .await
            .unwrap_err(),
        ProviderToolError::InvalidCall
    );
    let operation = uuid::Uuid::new_v4();
    let args = json!({"operationId":operation,"name":"Provider correlation fixture"});
    let reply = server
        .call_assistant_provider(&run, call("call_1", "profile_create", args.clone()))
        .await
        .unwrap();
    assert_eq!(reply.run, run.identity());
    assert_eq!(reply.call_id, "call_1");
    assert_eq!(reply.result["ok"], true, "{:?}", reply.result);

    let second = uuid::Uuid::new_v4();
    let changed = json!({"operationId":second,"name":"Invalid duplicate"});
    assert_eq!(
        server
            .call_assistant_provider(&run, call("call_1", "profile_create", changed))
            .await
            .unwrap_err(),
        ProviderToolError::Duplicate
    );
    assert!(server.assistant_operation_receipt(&run, second).is_none());
    let replay = server
        .call_assistant_provider(&run, call("call_2", "profile_create", args))
        .await
        .unwrap();
    assert_eq!(reply.result, replay.result);

    let replacement = server
        .start_assistant_run(RunProvider::Embedded, 12)
        .unwrap();
    assert_eq!(
        server
            .deliver_provider_result(&run, "call_1".into(), reply.result.clone())
            .unwrap_err(),
        ProviderToolError::Retired
    );
    assert!(server
        .assistant_operation_receipt(&run, operation)
        .is_some());
    assert_eq!(
        server
            .call_assistant_provider(&run, call("late", "profiles_list", json!({})))
            .await
            .unwrap_err(),
        ProviderToolError::Retired
    );
    let next = server
        .call_assistant_provider(&replacement, call("call_1", "profiles_list", json!({})))
        .await
        .unwrap();
    assert_eq!(next.run, replacement.identity());
    assert_ne!(reply.run, next.run);
    server.shutdown();
}

#[tokio::test]
async fn callback_ids_are_bounded_and_keep_separate_capacity_for_urgent_work() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server
        .start_assistant_run(RunProvider::Embedded, 1)
        .unwrap();
    let ids = &run.provider_calls;
    for index in 0..MAX_CALLS_PER_RUN {
        ids.reserve(&format!("call_{index}"), false).unwrap();
    }
    assert_eq!(
        ids.reserve("call_0", true),
        Err(ProviderToolError::Duplicate)
    );
    assert_eq!(
        ids.reserve("another", false),
        Err(ProviderToolError::Capacity)
    );
    let urgent = server
        .call_assistant_provider(
            &run,
            call(
                "stop",
                "profile_stop",
                json!({
                    "operationId": uuid::Uuid::new_v4()
                }),
            ),
        )
        .await
        .unwrap();
    assert_eq!(urgent.result["ok"], true, "{:?}", urgent.result);
    for index in 1..MAX_URGENT_CALLS_PER_RUN {
        ids.reserve(&format!("urgent_{index}"), true).unwrap();
    }
    assert_eq!(
        ids.reserve("another_stop", true),
        Err(ProviderToolError::Capacity)
    );
    server.shutdown();
}
