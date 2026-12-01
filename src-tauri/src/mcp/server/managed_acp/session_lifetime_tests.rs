use super::*;
use crate::mcp::managed_acp::{model::Selection, wire};
use serde_json::{json, Value};
use std::path::Path;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::sync::CancellationToken;

#[tokio::test(start_paused = true)]
async fn initialized_chat_waits_past_the_previous_turn_deadline() {
    let (started, ready) = oneshot::channel();
    let work = async move {
        started.send(()).unwrap();
        tokio::time::sleep(Duration::from_secs(180)).await;
        Ok::<_, String>("completed")
    };
    assert_eq!(wait_session(work, ready, None).await.unwrap(), "completed");
}

#[tokio::test(start_paused = true)]
async fn startup_and_connection_checks_still_have_deadlines() {
    let (_started, ready) = oneshot::channel();
    let work = std::future::pending::<Result<(), String>>();
    assert!(wait_session(work, ready, None)
        .await
        .unwrap_err()
        .contains("connection setup"));
    let (started, ready) = oneshot::channel();
    let work = async move {
        started.send(()).unwrap();
        tokio::time::sleep(Duration::from_secs(180)).await;
        Ok::<_, String>(())
    };
    assert!(wait_session(work, ready, Some(Duration::from_secs(25)))
        .await
        .unwrap_err()
        .contains("validation check"));
}

#[tokio::test(start_paused = true)]
async fn stopping_a_long_running_protocol_turn_sends_cancel_and_settles() {
    let (client, agent) = tokio::io::duplex(8192);
    let (read, write) = tokio::io::split(client);
    let (read_agent, mut write_agent) = tokio::io::split(agent);
    let cancellation = CancellationToken::new();
    let stop = cancellation.clone();
    let agent = tokio::spawn(async move {
        let mut read = BufReader::new(read_agent);
        for reply in [
            json!({"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}),
            json!({"jsonrpc":"2.0","id":2,"result":{"sessionId":"long-turn"}}),
        ] {
            let mut line = String::new();
            read.read_line(&mut line).await.unwrap();
            write_agent
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
        let mut line = String::new();
        read.read_line(&mut line).await.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap()["method"],
            "session/prompt"
        );
        tokio::time::sleep(Duration::from_secs(180)).await;
        stop.cancel();
        line.clear();
        read.read_line(&mut line).await.unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap()["method"],
            "session/cancel"
        );
        write_agent
            .write_all(
                b"{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"cancelled\"}}\n",
            )
            .await
            .unwrap();
    });
    let (started, ready) = oneshot::channel();
    let work = wire::check_session(
        BufReader::new(read),
        write,
        Path::new("C:/empty"),
        Some("Wait for the profile"),
        &cancellation,
        |_| {},
        None,
        None,
        Selection::Default,
        None,
        Some(started),
    );
    let result = wait_session(work, ready, None).await.unwrap();
    assert_eq!(result.answer.unwrap().stop_reason, "cancelled");
    agent.await.unwrap();
}
