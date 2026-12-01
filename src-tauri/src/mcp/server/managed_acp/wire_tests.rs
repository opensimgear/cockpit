use super::*;
use serde_json::Value;
use tokio::io::{split, BufReader};
use tokio::sync::oneshot;
use tokio_util::sync::CancellationToken;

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
        &CancellationToken::new(),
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
            &CancellationToken::new(),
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
            &CancellationToken::new(),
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
    let (client, agent) = tokio::io::duplex(MAX_INCOMING_FRAME_BYTES + 4096);
    let (client_read, client_write) = split(client);
    let (_agent_read, mut agent_write) = split(agent);
    let worker = tokio::spawn(async move {
        let oversized = vec![b' '; MAX_INCOMING_FRAME_BYTES + 1];
        agent_write.write_all(&oversized).await.unwrap();
        agent_write.write_all(b"\n").await.unwrap();
    });
    let error = check(
        BufReader::new(client_read),
        client_write,
        Path::new("C:/cockpit"),
        None,
        &CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(error, "The installed agent exceeded the ACP message limit.");
    worker.await.unwrap();
}

#[tokio::test]
async fn long_session_progress_does_not_consume_the_control_message_budget() {
    let update = |session: &str| json!({
        "jsonrpc":"2.0", "method":"session/update", "params":{
            "sessionId":session, "update":{"sessionUpdate":"agent_thought_chunk",
                "content":{"type":"text","text":"Preparing the profile"}}
        }
    });
    for session in ["active", "other"] {
        let frame = format!("{}\n", update(session));
        let mut frames = frame.repeat(MAX_PROMPT_CONTROL_MESSAGES + 128);
        frames.push_str(&format!("{}\n{}\n",
            json!({"jsonrpc":"2.0","method":"session/update","params":{
                "sessionId":"active","update":{"sessionUpdate":"agent_message_chunk",
                    "content":{"type":"text","text":"Profile saved."}}
            }}),
            json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}),
        ));
        let mut answer = String::new();
        let result = response(&mut BufReader::new(frames.as_bytes()), &mut tokio::io::sink(), 3,
            Some("active"), &mut answer, &mut |_| {}, &mut Vec::new(), &CancellationToken::new(), None, None).await;
        if session == "active" {
            assert_eq!(result.unwrap()["stopReason"], "end_turn");
            assert_eq!(answer, "Profile saved.");
        } else {
            assert!(result.unwrap_err().contains("too many control messages"));
            assert!(answer.is_empty());
        }
    }
}

#[tokio::test]
async fn distinguishes_a_truncated_frame_from_an_oversized_frame() {
    let (client, agent) = tokio::io::duplex(8192);
    let (client_read, client_write) = split(client);
    let (agent_read, mut agent_write) = split(agent);
    let worker = tokio::spawn(async move {
        receive(&mut BufReader::new(agent_read)).await;
        agent_write
            .write_all(b"{\"jsonrpc\":\"2.0\"")
            .await
            .unwrap();
        agent_write.shutdown().await.unwrap();
    });
    let error = check(
        BufReader::new(client_read),
        client_write,
        Path::new("C:/cockpit"),
        None,
        &CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        "The installed agent returned an incomplete ACP message."
    );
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

        let payload = json!({"rows":"Fixture value with \"quotes\".\n".repeat(3072)});
        let update = json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":"chosen-session","update":{
                "sessionUpdate":"tool_call_update","toolCallId":"profile-status","status":"completed",
                "rawOutput":{"structuredContent":payload,"content":[{"type":"text","text":payload.to_string()}]}
            }
        }});
        assert!(update.to_string().len() > 2 * MAX_OUTGOING_FRAME_BYTES);
        respond(&mut agent_write, update).await;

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
        &CancellationToken::new(),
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
async fn cancellation_notifies_the_session_and_keeps_only_text_received_before_stop() {
    let (client, agent) = tokio::io::duplex(8192);
    let (client_read, client_write) = split(client);
    let (agent_read, mut agent_write) = split(agent);
    let mut agent_read = BufReader::new(agent_read);
    let cancellation = CancellationToken::new();
    let worker_cancellation = cancellation.clone();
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
            json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"cancel-session"}}),
        )
        .await;
        let prompt = receive(&mut agent_read).await;
        assert_eq!(prompt["method"], "session/prompt");

        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","method":"session/update","params":{
                "sessionId":"cancel-session","update":{"sessionUpdate":"agent_message_chunk",
                "content":{"type":"text","text":"kept"}}
            }}),
        )
        .await;
        let late_update = serde_json::to_vec(&json!({"jsonrpc":"2.0","method":"session/update","params":{
            "sessionId":"cancel-session","update":{"sessionUpdate":"agent_message_chunk",
            "content":{"type":"text","text":"discarded"}}
        }}))
        .unwrap();
        let split_at = late_update.len() / 2;
        agent_write.write_all(&late_update[..split_at]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(worker_cancellation.is_cancelled());

        let cancel = receive(&mut agent_read).await;
        assert_eq!(cancel["jsonrpc"], "2.0");
        assert_eq!(cancel["method"], "session/cancel");
        assert!(cancel.get("id").is_none());
        assert_eq!(cancel["params"]["sessionId"], "cancel-session");

        agent_write.write_all(&late_update[split_at..]).await.unwrap();
        agent_write.write_all(b"\n").await.unwrap();
        respond(
            &mut agent_write,
            json!({"jsonrpc":"2.0","id":3,"result":{"stopReason":"cancelled"}}),
        )
        .await;
    });

    let (chunk_seen, chunk_confirmed) = oneshot::channel();
    let check_cancellation = cancellation.clone();
    let check = tokio::spawn(async move {
        let mut chunks = Vec::new();
        let mut chunk_seen = Some(chunk_seen);
        let result = check(
            BufReader::new(client_read),
            client_write,
            Path::new("C:/cockpit"),
            Some("stop me"),
            &check_cancellation,
            |chunk| {
                chunks.push(chunk.to_owned());
                if let Some(chunk_seen) = chunk_seen.take() {
                    let _ = chunk_seen.send(());
                }
            },
        )
        .await;
        (result, chunks)
    });
    chunk_confirmed.await.unwrap();
    cancellation.cancel();

    let (result, chunks) = check.await.unwrap();
    let result = result.unwrap();
    assert_eq!(chunks, ["kept"]);
    assert_eq!(
        serde_json::to_value(result).unwrap()["answer"],
        json!({"text":"kept","stopReason":"cancelled"})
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
        &CancellationToken::new(),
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
        &CancellationToken::new(),
        |_| {},
    )
    .await
    .unwrap_err();
    assert_eq!(error, "The prompt is empty or exceeds the ACP message limit.");
}
