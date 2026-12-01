use super::*;
use crate::{gateways::GatewayManager, mcp::RunProvider};
use serde_json::json;

fn call(id: &str, name: &str, arguments: Value) -> ProviderToolCall {
    ProviderToolCall {
        call_id: id.into(),
        name: name.into(),
        arguments: arguments.as_object().unwrap().clone(),
    }
}

#[test]
fn assistant_catalogue_pages_reach_every_callable_native_schema() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let run = server
        .start_assistant_run(RunProvider::Embedded, 1)
        .unwrap();
    let operator_tools = [
        "assistant_api_connection_enroll",
        "assistant_api_connection_get",
        "assistant_api_connection_probe",
        "assistant_api_connection_probe_draft",
        "assistant_api_connection_remove",
        "assistant_conversation_clear",
        "assistant_conversation_get",
        "assistant_ollama_probe",
        "assistant_ollama_settings_save",
        "assistant_provider_select",
        "assistant_turn_start",
        "assistant_turn_status",
        "assistant_turn_stop",
    ];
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
    for (generation, provider) in [
        RunProvider::Embedded,
        RunProvider::ApiKey,
        RunProvider::ManagedAcp,
    ]
    .into_iter()
    .enumerate()
    {
        let run = server
            .start_assistant_run(provider, generation as u64 + 1)
            .unwrap();
        let request =
            json!({"operationId":uuid::Uuid::new_v4(),"expectedRevision":0,"provider":"ollama"});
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
        assert_eq!(disabled.result["error"]["code"], "access_denied");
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
