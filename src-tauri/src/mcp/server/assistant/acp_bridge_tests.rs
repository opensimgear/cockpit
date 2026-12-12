use super::*;

#[test]
fn auto_assesses_only_the_sanitized_action_and_requires_an_exact_destructive_verdict() {
    assert!(flags_destruction("end_turn", " DESTRUCTIVE\n"));
    assert!(!flags_destruction("max_tokens", "DESTRUCTIVE"));
    assert!(!flags_destruction("end_turn", "DESTRUCTIVE, then continue"));
    assert!(!flags_destruction("end_turn", "UNKNOWN"));
    let prompt = validation_prompt("profile_delete", &json!({"id":"profile-1", "password":"private"}));
    assert!(prompt.contains(r#""tool":"profile_delete""#));
    assert!(prompt.contains("id = profile-1"));
    assert!(!prompt.contains("private"));
}
use crate::gateways::GatewayManager;
use std::io::BufRead;

fn rpc_body(response: ureq::Response) -> Value {
    if response
        .header("Content-Type")
        .is_some_and(|header| header.starts_with("text/event-stream"))
    {
        return std::io::BufReader::new(response.into_reader())
            .lines()
            .map_while(Result::ok)
            .find_map(|line| {
                line.strip_prefix("data:")
                    .and_then(|value| serde_json::from_str(value.trim()).ok())
            })
            .unwrap();
    }
    response.into_json().unwrap()
}

#[test]
fn acp_history_keeps_recent_complete_turns_within_the_adapter_budget() {
    let history = [
        HistoryTurn {
            prompt: "old prompt".into(),
            text: "ü".repeat(4096),
        },
        HistoryTurn {
            prompt: "recent prompt".into(),
            text: "recent response".into(),
        },
    ];
    let prompt = "a".repeat(8192);
    let composed = acp_prompt(&prompt, &history, "Current Cockpit page at send time.\n{\"view\":\"profiles\",\"label\":\"Saved profile\"}\n\n");
    assert!(composed.len() <= managed_acp::MAX_PROMPT_BYTES);
    assert!(composed.contains("recent response"));
    assert!(composed.contains("\"view\":\"profiles\""));
    assert!(!composed.contains("old prompt"));
    assert!(composed.ends_with(&prompt));
}

#[tokio::test]
async fn acp_bridge_authenticates_and_retires_scoped_tool_calls() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_assistant_generation(request, 1, RunProvider::ManagedAcp).unwrap();
    let operations = Arc::new(Mutex::new(Vec::new()));
    let bridge = open(Handler {
        server: server.clone(),
        run: run.clone(),
        operations: operations.clone(),
        progress: progress::Reporter::new(server.clone(), run.clone(), request, None),
        permission_mode: PermissionMode::Yolo,
        auto_review: None,
        permission_gate: Arc::default(),
    })
    .await
    .unwrap();
    let url = bridge.endpoint.url.clone();
    let token = bridge.endpoint.token.clone();
    let operation = Uuid::new_v4().to_string();
    let recorded_operation = operation.clone();
    tokio::task::spawn_blocking(move || {
        let client = ureq::AgentBuilder::new().try_proxy_from_env(false).timeout(std::time::Duration::from_secs(5)).build();
        let post = |authorization: &str, session: &str, body: Value| {
            let mut query = client.post(&url)
                .set("Accept", "application/json, text/event-stream")
                .set("Authorization", &format!("Bearer {authorization}"));
            if !session.is_empty() {
                query = query.set("Mcp-Session-Id", session).set("MCP-Protocol-Version", "2025-11-25");
            }
            query.send_json(body)
        };
        let init = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"acp fixture","version":"1"}
        }});
        assert!(matches!(post("wrong", "", init.clone()), Err(ureq::Error::Status(401, _))));
        let initial = post(&token, "", init).unwrap();
        let session = initial.header("Mcp-Session-Id").unwrap().to_owned();
        assert!(rpc_body(initial)["result"]["capabilities"]["resources"].is_object());
        post(&token, &session, json!({"jsonrpc":"2.0","method":"notifications/initialized"})).unwrap();
        let resources = rpc_body(post(&token, &session, json!({"jsonrpc":"2.0","id":5,"method":"resources/list"})).unwrap());
        let listed = resources["result"]["resources"].as_array().unwrap();
        assert!(listed.iter().all(|item| is_reference(item["uri"].as_str().unwrap())));
        let read = |uri| json!({"jsonrpc":"2.0","id":6,"method":"resources/read","params":{"uri":uri}});
        for uri in ["cockpit://guide/configuration", "cockpit://schemas/profile", "cockpit://schemas/local-assignment"] {
            assert!(listed.iter().any(|entry| entry["uri"] == uri));
            let reply = rpc_body(post(&token, &session, read(uri)).unwrap());
            let content = &reply["result"]["contents"][0];
            assert_eq!(content["uri"], uri);
            let document: Value = serde_json::from_str(content["text"].as_str().unwrap()).unwrap();
            assert_eq!(document["ok"], true);
            assert!(document["data"].is_object());
        }
        for uri in ["cockpit://status", "cockpit://schemas/unknown", "file:///local-reference"] {
            assert!(rpc_body(post(&token, &session, read(uri)).unwrap())["error"].is_object());
        }
        let listed = rpc_body(post(&token, &session, json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap());
        let tools = listed["result"]["tools"].as_array().unwrap();
        assert!(tools.iter().any(|tool| tool["name"] == "profiles_list"));
        assert!(!tools.iter().any(|tool| tool["name"] == "assistant_provider_select"));
        let call = json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"profiles_list","arguments":{}}});
        let listed = rpc_body(post(&token, &session, call.clone()).unwrap());
        assert_eq!(listed["result"]["structuredContent"]["ok"], true);
        let created = rpc_body(post(&token, &session, json!({"jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"profile_create","arguments":{"operationId":operation,"name":"ACP bridge fixture profile"}}
        })).unwrap());
        assert_eq!(created["result"]["structuredContent"]["ok"], true, "{created}");
        let grant = Uuid::new_v4();
        let proposed = rpc_body(post(&token, &session, json!({
            "jsonrpc":"2.0", "id":7, "method":"tools/call",
            "params":{"name":"mcp_credential_create","arguments":{
                "operationId":grant, "name":"ACP review", "scope":"write", "expectedSettingsRevision":0
            }}
        })).unwrap());
        let pending = &proposed["result"]["structuredContent"]["data"];
        assert_eq!(pending["state"], "awaiting-approval", "{proposed}");
        assert_eq!(pending["operationId"], grant.to_string());
        assert!(pending.get("token").is_none());
        assert_eq!(server.status()["settingsRevision"], 0);
        assert!(server.stop_assistant(request, Some(&run)));
        let receipt = server.assistant_operation_receipt(&run, grant).unwrap();
        assert_eq!(receipt.phase, crate::mcp_tools::OperationPhase::Cancelled);
        assert_eq!(receipt.proposal_id.unwrap().to_string(), pending["proposalId"]);
        assert_eq!(server.status()["credentials"], json!([]));
        let retired = post(&token, &session, call);
        if let Ok(response) = retired {
            let body = rpc_body(response);
            assert!(body.get("error").is_some());
        }
    }).await.unwrap();
    let operations = operations.lock().unwrap();
    assert_eq!(operations.len(), 2);
    assert_eq!(operations[1].tool, "mcp_credential_create");
    assert_eq!(operations[1].state, "awaiting-approval");
    assert_eq!(operations[0].tool, "profile_create");
    assert_eq!(
        operations[0].operation_id.as_deref(),
        Some(recorded_operation.as_str())
    );
    assert_eq!(operations[0].state, "completed");
}
