use super::*;
use serde_json::Value;
use tokio::io::{split, BufReader};

async fn receive<R: AsyncBufRead + Unpin>(read: &mut R) -> Value {
    let mut line = Vec::new();
    read.read_until(b'\n', &mut line).await.unwrap();
    serde_json::from_slice(&line).unwrap()
}

async fn respond<W: AsyncWrite + Unpin>(write: &mut W, value: Value) {
    write
        .write_all(&serde_json::to_vec(&value).unwrap())
        .await
        .unwrap();
    write.write_all(b"\n").await.unwrap();
}

#[tokio::test]
async fn initializes_and_creates_a_session_over_newline_delimited_json_rpc() {
    let (client, agent) = tokio::io::duplex(8192);
    let (client_read, client_write) = split(client);
    let (agent_read, mut agent_write) = split(agent);
    let mut agent_read = BufReader::new(agent_read);
    let worker = tokio::spawn(async move {
        let initialize = receive(&mut agent_read).await;
        assert_eq!(initialize["method"], "initialize");
        assert_eq!(initialize["params"]["protocolVersion"], 1);
        assert_eq!(initialize["params"]["clientCapabilities"], json!({}));
        assert_eq!(
            initialize["params"]["clientInfo"]["name"],
            "opensimgear-cockpit"
        );
        assert_eq!(
            initialize["params"]["clientInfo"]["title"],
            "OpenSimGear Cockpit"
        );
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":999,"method":"client/log","params":{}}),
        )
        .await;
        let request = receive(&mut agent_read).await;
        assert_eq!(request["id"], 999);
        assert_eq!(request["error"]["code"], -32601);
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":1,"result":{
                "protocolVersion":1,"agentCapabilities":{},"agentInfo":{"name":"Fixture Agent"}
            }}),
        )
        .await;

        let session = receive(&mut agent_read).await;
        assert_eq!(session["method"], "session/new");
        assert_eq!(session["params"]["cwd"], "C:/cockpit");
        assert_eq!(session["params"]["mcpServers"], json!([]));
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"fixture-session"}}),
        )
        .await;
    });

    let result = check(
        BufReader::new(client_read),
        client_write,
        Path::new("C:/cockpit"),
        None,
        |_| {},
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(result).unwrap(),
        json!({"protocolVersion":1,"agentName":"Fixture Agent"})
    );
    worker.await.unwrap();
}

#[tokio::test]
async fn refuses_a_different_protocol_version_and_sanitizes_agent_errors() {
    for (reply, expected) in [
        (
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":2}}),
            "The installed agent does not support ACP version 1.",
        ),
        (
            json!({"jsonrpc":"2.0","id":1,"error":{"code":401,"message":"private token detail"}}),
            "The installed agent rejected ACP initialization or session creation.",
        ),
    ] {
        let (client, agent) = tokio::io::duplex(8192);
        let (client_read, client_write) = split(client);
        let (agent_read, mut agent_write) = split(agent);
        let mut agent_read = BufReader::new(agent_read);
        let worker = tokio::spawn(async move {
            let _ = receive(&mut agent_read).await;
            respond(&mut agent_write, reply).await;
        });
        let error = check(
            BufReader::new(client_read),
            client_write,
            Path::new("C:/cockpit"),
            None,
            |_| {},
        )
        .await
        .unwrap_err();
        assert_eq!(error, expected);
        assert!(!error.contains("private token detail"));
        worker.await.unwrap();
    }
}

#[tokio::test]
async fn rejects_mismatched_response_ids_and_invalid_session_ids() {
    for reply in [
        json!({"jsonrpc":"2.0","id":3,"result":{"protocolVersion":1}}),
        json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
    ] {
        let (client, agent) = tokio::io::duplex(8192);
        let (client_read, client_write) = split(client);
        let (agent_read, mut agent_write) = split(agent);
        let mut agent_read = BufReader::new(agent_read);
        let invalid_session = reply["id"] == 1;
        let worker = tokio::spawn(async move {
            let _ = receive(&mut agent_read).await;
            respond(&mut agent_write, reply).await;
            if invalid_session {
                let _ = receive(&mut agent_read).await;
                respond(
                    &mut agent_write,
                    json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"  "}}),
                )
                .await;
            }
        });
        let error = check(
            BufReader::new(client_read),
            client_write,
            Path::new("C:/cockpit"),
            None,
            |_| {},
        )
        .await;
        if invalid_session {
            assert_eq!(error.unwrap_err(), INVALID);
        } else {
            assert_eq!(error.unwrap_err(), INVALID);
        }
        worker.await.unwrap();
    }
}

#[tokio::test]
async fn rejects_oversized_frames() {
    let (client, agent) = tokio::io::duplex(MAX_FRAME_BYTES + 4096);
    let (client_read, client_write) = split(client);
    let (_agent_read, mut agent_write) = split(agent);
    let worker = tokio::spawn(async move {
        let oversized = vec![b' '; MAX_FRAME_BYTES + 1];
        agent_write.write_all(&oversized).await.unwrap();
        agent_write.write_all(b"\n").await.unwrap();
    });
    let error = check(
        BufReader::new(client_read),
        client_write,
        Path::new("C:/cockpit"),
        None,
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(error, "The installed agent exceeded the ACP message limit.");
    worker.await.unwrap();
}

#[tokio::test]
async fn streams_only_text_chunks_for_the_created_session_and_returns_stop_reason() {
    let (client, agent) = tokio::io::duplex(8192);
    let (client_read, client_write) = split(client);
    let (agent_read, mut agent_write) = split(agent);
    let mut agent_read = BufReader::new(agent_read);
    let worker = tokio::spawn(async move {
        let _ = receive(&mut agent_read).await;
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
        )
        .await;
        let _ = receive(&mut agent_read).await;
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"chosen-session"}}),
        )
        .await;
        let prompt = receive(&mut agent_read).await;
        assert_eq!(prompt["id"], 3);
        assert_eq!(prompt["method"], "session/prompt");
        assert_eq!(prompt["params"]["sessionId"], "chosen-session");
        assert_eq!(
            prompt["params"]["prompt"],
            json!([{"type":"text","text":"Summarize this fixture."}])
        );

        for (session_id, kind, text) in [
            ("other-session", "agent_message_chunk", "ignored"),
            ("chosen-session", "agent_thought_chunk", "private"),
            ("chosen-session", "agent_message_chunk", "Fixture "),
            ("chosen-session", "agent_message_chunk", "answer."),
        ] {
            respond(
                &mut agent_write,
                json!({"jsonrpc":"2.0","method":"session/update","params":{
                    "sessionId":session_id,"update":{"sessionUpdate":kind,
                    "content":{"type":"text","text":text}}
                }}),
            )
            .await;
        }
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}),
        )
        .await;
    });

    let mut chunks = Vec::new();
    let result = check(
        BufReader::new(client_read),
        client_write,
        Path::new("C:/cockpit"),
        Some("Summarize this fixture."),
        |chunk| chunks.push(chunk.to_owned()),
    )
    .await
    .unwrap();
    assert_eq!(chunks, ["Fixture ", "answer."]);
    assert_eq!(
        serde_json::to_value(result).unwrap()["answer"],
        json!({"text":"Fixture answer.","stopReason":"end_turn"})
    );
    worker.await.unwrap();
}

#[tokio::test]
async fn rejects_unknown_stop_reasons_and_oversized_prompts() {
    let (client, agent) = tokio::io::duplex(8192);
    let (client_read, client_write) = split(client);
    let (agent_read, mut agent_write) = split(agent);
    let mut agent_read = BufReader::new(agent_read);
    let worker = tokio::spawn(async move {
        let _ = receive(&mut agent_read).await;
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
        )
        .await;
        let _ = receive(&mut agent_read).await;
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"session"}}),
        )
        .await;
        let _ = receive(&mut agent_read).await;
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"unexpected"}}),
        )
        .await;
    });
    let error = check(
        BufReader::new(client_read),
        client_write,
        Path::new("C:/cockpit"),
        Some("prompt"),
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(error, INVALID);
    worker.await.unwrap();

    let (client, _agent) = tokio::io::duplex(8192);
    let (client_read, client_write) = split(client);
    let error = check(
        BufReader::new(client_read),
        client_write,
        Path::new("C:/cockpit"),
        Some(&"x".repeat(MAX_PROMPT_BYTES + 1)),
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(error, "The prompt is empty or exceeds the ACP message limit.");
}
