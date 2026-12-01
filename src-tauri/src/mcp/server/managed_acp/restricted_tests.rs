use super::*;
use tokio::io::{split, BufReader};

#[tokio::test]
async fn protected_http_bridge_is_sent_only_after_capability_negotiation() {
    for supports_http in [true, false] {
        let (client, agent) = tokio::io::duplex(8192);
        let (read, write) = split(client);
        let (read_agent, mut write_agent) = split(agent);
        let mut read_agent = BufReader::new(read_agent);
        let agent = tokio::spawn(async move {
            let _ = receive(&mut read_agent).await;
            send(&mut write_agent, json!({"jsonrpc":"2.0","id":1,"result":{
                "protocolVersion":1,"agentCapabilities":{"mcpCapabilities":{"http":supports_http}}
            }})).await.unwrap();
            if !supports_http {
                return;
            }
            let session = receive(&mut read_agent).await;
            assert_eq!(
                session["params"]["mcpServers"],
                json!([{
                    "type":"http","name":"cockpit","url":"http://127.0.0.1:1234/mcp",
                    "headers":[{"name":"Authorization","value":"Bearer test-only-token"}]
                }])
            );
            send(
                &mut write_agent,
                json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"native"}}),
            )
            .await
            .unwrap();
        });
        let endpoint = super::super::NativeMcpEndpoint {
            url: "http://127.0.0.1:1234/mcp".into(),
            token: zeroize::Zeroizing::new("test-only-token".into()),
            gemini_name: "cockpit_test".into(),
        };
        let result = check_restricted(
            BufReader::new(read),
            write,
            Path::new("C:/empty"),
            None,
            &CancellationToken::new(),
            |_| {},
            None,
            Some(&endpoint),
        )
        .await;
        if supports_http {
            assert!(result.is_ok());
        } else {
            assert!(result
                .unwrap_err()
                .contains("does not advertise HTTP MCP support"));
        }
        agent.await.unwrap();
    }
}

async fn receive<R: AsyncBufRead + Unpin>(read: &mut R) -> Value {
    let mut line = Vec::new();
    read.read_until(b'\n', &mut line).await.unwrap();
    serde_json::from_slice(&line).unwrap()
}

#[tokio::test]
async fn native_turn_requires_mode_and_denies_permission_and_host_methods() {
    for mode_available in [true, false] {
        let (client, agent) = tokio::io::duplex(8192);
        let (read, write) = split(client);
        let (read_agent, mut write_agent) = split(agent);
        let mut read_agent = BufReader::new(read_agent);
        let agent = tokio::spawn(async move {
            let _ = receive(&mut read_agent).await;
            send(
                &mut write_agent,
                json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
            )
            .await
            .unwrap();
            let session = receive(&mut read_agent).await;
            assert_eq!(session["params"]["mcpServers"], json!([]));
            send(&mut write_agent, json!({"jsonrpc":"2.0","id":2,"result":{
                "sessionId":"native", "modes":{"availableModes":if mode_available {json!([{"id":"plan"}])} else {json!([])}}
            }})).await.unwrap();
            if !mode_available {
                return;
            }
            let mode = receive(&mut read_agent).await;
            assert_eq!(mode["method"], "session/set_mode");
            assert_eq!(mode["params"]["modeId"], "plan");
            send(
                &mut write_agent,
                json!({"jsonrpc":"2.0","id":4,"result":{}}),
            )
            .await
            .unwrap();
            assert_eq!(receive(&mut read_agent).await["method"], "session/prompt");
            for method in [
                "session/request_permission",
                "fs/read_text_file",
                "terminal/create",
            ] {
                send(
                    &mut write_agent,
                    json!({"jsonrpc":"2.0","id":"agent-request","method":method,"params":{
                        "sessionId":"native", "options":[{"optionId":"allow","kind":"allow_always"}]
                    }}),
                )
                .await
                .unwrap();
                let denied = receive(&mut read_agent).await;
                if method == "session/request_permission" {
                    assert_eq!(denied["result"]["outcome"]["outcome"], "cancelled");
                } else {
                    assert_eq!(denied["error"]["code"], -32601);
                }
            }
            send(
                &mut write_agent,
                json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}),
            )
            .await
            .unwrap();
        });
        let result = check_restricted(
            BufReader::new(read),
            write,
            Path::new("C:/empty"),
            Some("Hello"),
            &CancellationToken::new(),
            |_| {},
            Some("plan"),
            None,
        )
        .await;
        if mode_available {
            assert!(result.is_ok());
        } else {
            assert!(result.unwrap_err().contains("does not advertise"));
        }
        agent.await.unwrap();
    }
}

#[tokio::test]
async fn restricted_turn_stops_when_agent_reports_an_elevated_mode() {
    let (client, agent) = tokio::io::duplex(8192);
    let (mut read, mut write) = split(client);
    let (_read_agent, mut write_agent) = split(agent);
    send(&mut write_agent, json!({"jsonrpc":"2.0","method":"session/update","params":{
        "sessionId":"native","update":{"sessionUpdate":"current_mode_update","currentModeId":"bypassPermissions"}
    }})).await.unwrap();
    let error = response(
        &mut BufReader::new(&mut read),
        &mut write,
        3,
        Some("native"),
        &mut String::new(),
        &mut |_| {},
        &mut Vec::new(),
        &CancellationToken::new(),
        Some("plan"),
        None,
    )
    .await
    .unwrap_err();
    assert!(error.contains("left the required restricted mode"));
}
