use super::*;

#[test]
fn codex_handoff_requires_a_correlated_private_mcp_tool_and_is_one_shot() {
    let name = "cockpit_private";
    let mut bridge =
        session_contract::BridgePermissions::new(Some(super::super::NativeProvider::Codex), name)
            .unwrap();
    let mut call = json!({"jsonrpc":"2.0","method":"session/update","params":{
        "sessionId":"exact","update":{
            "sessionUpdate":"tool_call","toolCallId":"profile-write","kind":"execute",
            "rawInput":{"server":name,"tool":"profile_create","arguments":{"name":"Fixture"}}
        }
    }});
    let params = json!({"sessionId":"exact","_meta":{"is_mcp_tool_approval":true},
        "toolCall":{"toolCallId":"profile-write","kind":"execute"},
        "options":[{"optionId":"forever","kind":"allow_always"},{"optionId":"once","kind":"allow_once"}]
    });
    assert_eq!(
        bridge.outcome(&params, Some("exact"))["outcome"],
        "cancelled"
    );
    call["params"]["update"]["rawInput"]["server"] = json!("another-server");
    bridge.observe(&call, "exact");
    assert_eq!(
        bridge.outcome(&params, Some("exact"))["outcome"],
        "cancelled"
    );
    call["params"]["update"]["rawInput"]["server"] = json!(name);
    bridge.observe(&call, "another-session");
    assert_eq!(
        bridge.outcome(&params, Some("exact"))["outcome"],
        "cancelled"
    );
    bridge.observe(&call, "exact");
    let mut host_permission = params.clone();
    host_permission.as_object_mut().unwrap().remove("_meta");
    assert_eq!(
        bridge.outcome(&host_permission, Some("exact"))["outcome"],
        "cancelled"
    );
    assert_eq!(
        bridge.outcome(&params, Some("exact")),
        json!({"outcome":"selected","optionId":"once"})
    );
    assert_eq!(
        bridge.outcome(&params, Some("exact"))["outcome"],
        "cancelled"
    );
}
use tokio::io::{split, BufReader};

#[test]
fn gemini_permission_selects_only_our_session_server_tool_and_allow_once() {
    let request = json!({"sessionId":"active","toolCall":{"_meta":{"gemini-cli":{"mcp":{
        "server_name":"cockpit_unique","tool_name":"profile_status"
    }}}},"options":[{"optionId":"always","kind":"allow_always"},{"optionId":"once","kind":"allow_once"}]});
    assert_eq!(
        session_contract::permission_outcome(&request, Some("active"), Some("cockpit_unique")),
        json!({"outcome":"selected","optionId":"once"})
    );
    for (path, value) in [
        ("/sessionId", json!("other")),
        (
            "/toolCall/_meta/gemini-cli/mcp/server_name",
            json!("cockpit"),
        ),
        (
            "/toolCall/_meta/gemini-cli/mcp/tool_name",
            json!("assistant_provider_select"),
        ),
        (
            "/toolCall/_meta/gemini-cli/mcp/tool_name",
            json!("invented_tool"),
        ),
        (
            "/options",
            json!([{"optionId":"always","kind":"allow_always"}]),
        ),
    ] {
        let mut unrelated = request.clone();
        *unrelated.pointer_mut(path).unwrap() = value;
        assert_eq!(
            session_contract::permission_outcome(
                &unrelated,
                Some("active"),
                Some("cockpit_unique")
            ),
            json!({"outcome":"cancelled"})
        );
    }
    assert_eq!(
        session_contract::permission_outcome(&request, Some("active"), None),
        json!({"outcome":"cancelled"})
    );
}

#[tokio::test]
async fn gemini_uses_an_ephemeral_server_name_and_denies_host_requests() {
    let (client, agent) = tokio::io::duplex(8192);
    let (read, write) = split(client);
    let (read_agent, mut write_agent) = split(agent);
    let agent = tokio::spawn(async move {
        let mut read = BufReader::new(read_agent);
        receive(&mut read).await;
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","id":1,"result":{
                "protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":true}}
            }}),
        )
        .await
        .unwrap();
        let setup = receive(&mut read).await;
        let server = setup["params"]["mcpServers"][0]["name"].as_str().unwrap();
        assert!(server.starts_with("cockpit_") && server.len() == 40);
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","id":2,"result":{
                "sessionId":"gemini","modes":{"availableModes":[{"id":"plan"}]}
            }}),
        )
        .await
        .unwrap();
        receive(&mut read).await;
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","id":4,"result":{}}),
        )
        .await
        .unwrap();
        receive(&mut read).await;
        for (method, params) in [
            (
                "session/request_permission",
                json!({"sessionId":"gemini","toolCall":{
                "_meta":{"gemini-cli":{"mcp":{"server_name":server,"tool_name":"profile_status"}}}},
                "options":[{"optionId":"once","kind":"allow_once"}]}),
            ),
            (
                "terminal/create",
                json!({"sessionId":"gemini","command":"unrelated"}),
            ),
        ] {
            send(
                &mut write_agent,
                json!({"jsonrpc":"2.0","id":"permission","method":method,"params":params}),
            )
            .await
            .unwrap();
            let reply = receive(&mut read).await;
            if method == "session/request_permission" {
                assert_eq!(
                    reply["result"]["outcome"],
                    json!({"outcome":"selected","optionId":"once"})
                );
            } else {
                assert_eq!(reply["error"]["code"], -32601);
            }
        }
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}),
        )
        .await
        .unwrap();
    });
    let endpoint = super::super::NativeMcpEndpoint {
        url: "http://127.0.0.1:1234/mcp".into(),
        token: zeroize::Zeroizing::new("test-token".into()),
        scoped_name: "cockpit_0123456789abcdef0123456789abcdef".into(),
    };
    check_session(
        BufReader::new(read),
        write,
        Path::new("C:/empty"),
        Some("Read state"),
        &CancellationToken::new(),
        |_| {},
        Some("plan"),
        Some(&endpoint),
        super::super::model::Selection::Default,
        Some(super::super::NativeProvider::Gemini),
        None,
    )
    .await
    .unwrap();
    agent.await.unwrap();
}

async fn receive<R: AsyncBufRead + Unpin>(read: &mut R) -> Value {
    let mut line = Vec::new();
    read.read_until(b'\n', &mut line).await.unwrap();
    serde_json::from_slice(&line).unwrap()
}

#[tokio::test]
async fn selects_and_fences_config_option_modes() {
    let (client, agent) = tokio::io::duplex(8192);
    let (read, write) = split(client);
    let (read_agent, mut write_agent) = split(agent);
    let agent = tokio::spawn(async move {
        let mut read = BufReader::new(read_agent);
        assert_eq!(
            receive(&mut read).await["params"]["clientCapabilities"],
            json!({})
        );
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
        )
        .await
        .unwrap();
        receive(&mut read).await;
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","id":2,"result":{
                "sessionId":"configured","configOptions":[{
                    "id":"mode","category":"mode","type":"select","currentValue":"build",
                    "options":[{"value":"build"},{"value":"plan"}]
                }]
            }}),
        )
        .await
        .unwrap();
        let mode = receive(&mut read).await;
        assert_eq!(mode["method"], "session/set_config_option");
        assert_eq!(
            mode["params"],
            json!({"sessionId":"configured","configId":"mode","value":"plan"})
        );
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","id":4,"result":{
                "configOptions":[{"id":"mode","category":"mode","currentValue":"plan"}]
            }}),
        )
        .await
        .unwrap();
        receive(&mut read).await;
        send(
            &mut write_agent,
            json!({"jsonrpc":"2.0","method":"session/update","params":{
                "sessionId":"configured","update":{"sessionUpdate":"config_option_update",
                    "configOptions":[{"id":"mode","category":"mode","currentValue":"build"}]}
            }}),
        )
        .await
        .unwrap();
    });
    let result = check_session(
        BufReader::new(read),
        write,
        Path::new("C:/empty"),
        Some("Read state"),
        &CancellationToken::new(),
        |_| {},
        Some("plan"),
        None,
        super::super::model::Selection::Default,
        Some(super::super::NativeProvider::OpenCode),
        None,
    )
    .await;
    assert!(result
        .unwrap_err()
        .contains("left the required restricted mode"));
    agent.await.unwrap();
}

#[tokio::test]
async fn pi_requires_delegation_and_an_enforced_cwd_only_boundary() {
    for (delegated, enforced) in [(false, true), (true, false), (true, true)] {
        let (client, agent) = tokio::io::duplex(8192);
        let (read, write) = split(client);
        let (read_agent, mut write_agent) = split(agent);
        let agent = tokio::spawn(async move {
            let mut read = BufReader::new(read_agent);
            assert_eq!(
                receive(&mut read).await["params"]["clientCapabilities"],
                json!({"fs":{"readTextFile":true,"writeTextFile":true},"terminal":true})
            );
            send(&mut write_agent, json!({"jsonrpc":"2.0","id":1,"result":{
                "protocolVersion":1,"agentCapabilities":{
                    "sessionCapabilities":{"additionalDirectories":{}},
                    "_meta":{"pi":{"delegation":{"readTextFile":delegated,"writeTextFile":delegated,"terminal":delegated}}}
                }
            }})).await.unwrap();
            if !delegated {
                return;
            }
            let session = receive(&mut read).await;
            assert_eq!(session["params"]["additionalDirectories"], json!([]));
            send(
                &mut write_agent,
                json!({"jsonrpc":"2.0","id":2,"result":{
                    "sessionId":"pi","_meta":{"pi":{"additionalDirectories":[],
                        "additionalDirectoriesEnforced":enforced}}
                }}),
            )
            .await
            .unwrap();
        });
        let result = check_session(
            BufReader::new(read),
            write,
            Path::new("C:/empty"),
            None,
            &CancellationToken::new(),
            |_| {},
            None,
            None,
            super::super::model::Selection::Default,
            Some(super::super::NativeProvider::Pi),
            None,
        )
        .await;
        assert_eq!(result.is_ok(), delegated && enforced);
        agent.await.unwrap();
    }
}
