use super::*;
use crate::{gateways::GatewayManager, mcp::chat_completions::Connection};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    thread,
};

const KEY: &str = "fixture-native-api-key";

#[tokio::test]
async fn exhausted_provider_workers_do_not_start_another_exchange() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let permits = server
        .provider_exchanges
        .clone()
        .try_acquire_many_owned(crate::mcp::MAX_PROVIDER_EXCHANGES as u32)
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let result = server
        .ask_ollama(
            Uuid::new_v4(),
            listener.local_addr().unwrap().port(),
            "fixture",
            "prompt",
        )
        .await;
    assert!(result.err().unwrap().contains("earlier turns"));
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    drop(permits);
    assert_eq!(
        server.provider_exchanges.available_permits(),
        crate::mcp::MAX_PROVIDER_EXCHANGES
    );
    server.shutdown();
}

fn receive(socket: &mut TcpStream) -> Value {
    socket
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(socket);
    let mut headers = Vec::new();
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        headers.push(line);
    }
    assert_eq!(headers[0], "POST /v1/chat/completions HTTP/1.1\r\n");
    assert!(headers.iter().any(|line| line
        .trim()
        .eq_ignore_ascii_case(&format!("authorization: Bearer {KEY}"))));
    let length = headers
        .iter()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().unwrap())
        })
        .unwrap();
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    assert!(!String::from_utf8_lossy(&body).contains(KEY));
    serde_json::from_slice(&body).unwrap()
}

fn respond(socket: &mut TcpStream, delta: Value, finish: &str) {
    let body = format!(
        "data: {}\n\ndata: {}\n\ndata: [DONE]\n\n",
        json!({"choices":[{"index":0,"delta":delta,"finish_reason":null}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":finish}]}),
    );
    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

fn call(id: &str, name: &str, arguments: Value) -> Value {
    json!({"role":"assistant","tool_calls":[{
        "index":0,"id":id,"type":"function",
        "function":{"name":name,"arguments":arguments.to_string()}
    }]})
}

#[tokio::test]
async fn chat_completions_discovers_and_executes_with_exact_wire_call_ids() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let operation = Uuid::new_v4();
    let fixture = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        assert_eq!(request["model"], "fixture-model");
        assert_eq!(request["stream"], true);
        assert_eq!(request["store"], false);
        assert!(!request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "profile_create"));
        respond(
            &mut socket,
            call("discover_exact", DISCOVER, json!({"name":"profile_create"})),
            "tool_calls",
        );

        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(
            messages[messages.len() - 2]["tool_calls"][0]["id"],
            "discover_exact"
        );
        assert_eq!(
            messages[messages.len() - 2]["tool_calls"][0]["function"]["arguments"],
            "{\"name\":\"profile_create\"}"
        );
        assert_eq!(messages.last().unwrap()["tool_call_id"], "discover_exact");
        assert!(messages.last().unwrap().get("tool_name").is_none());
        respond(
            &mut socket,
            call(
                "save_exact",
                "profile_create",
                json!({
                    "operationId":operation,"name":"API transport fixture"
                }),
            ),
            "tool_calls",
        );

        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(
            messages[messages.len() - 2]["tool_calls"][0]["id"],
            "save_exact"
        );
        assert_eq!(messages.last().unwrap()["tool_call_id"], "save_exact");
        let result: Value =
            serde_json::from_str(messages.last().unwrap()["content"].as_str().unwrap()).unwrap();
        assert_eq!(result["ok"], true);
        assert_eq!(result["data"]["document"]["name"], "API transport fixture");
        respond(
            &mut socket,
            json!({"role":"assistant","content":"Profile created."}),
            "stop",
        );
    });

    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_ollama(request).unwrap();
    let connection = Arc::new(Connection::new(&endpoint, KEY.into()).unwrap());
    let progress = Arc::new(Mutex::new(super::super::ProgressLog::default()));
    let answer = server
        .finish_assistant(
            run.clone(),
            request,
            Transport::ChatCompletions(connection),
            "fixture-model",
            "Create a profile",
            &[],
            Some(super::super::ProgressSink::Mcp(progress.clone())),
        )
        .await
        .unwrap();
    assert_eq!(answer.text, "Profile created.");
    assert_eq!(answer.operations.len(), 1);
    assert_eq!(
        answer.operations[0].operation_id,
        Some(operation.to_string())
    );
    assert_eq!(answer.operations[0].state, "completed");
    assert!(server
        .assistant_operation_receipt(&run, operation)
        .is_some());
    let progress = progress.lock().unwrap();
    let mut after = 0;
    let mut events = Vec::new();
    loop {
        let page = progress.page(after);
        events.extend(page["events"].as_array().unwrap().iter().cloned());
        if page["hasMore"] != true {
            break;
        }
        after = page["nextSequence"].as_u64().unwrap() as usize;
    }
    let finished = events
        .iter()
        .find(|event| event["kind"] == "tool-finished" && event["tool"] == "profile_create")
        .expect("live progress retains the finished native tool");
    assert_eq!(finished["operationId"], json!(operation));
    assert_eq!(finished["state"], "completed");
    assert!(events.iter().any(|event| event["kind"] == "tool-finished"
        && event["tool"] == DISCOVER && event.get("operationId").is_none()));
    let conflict = Ok(super::super::ProviderToolResult {
        run: run.identity(),
        call_id: "conflicted".into(),
        result: json!({"ok":false,"operationId":operation,"error":{"code":"operation_conflict"}}),
    });
    let mut conflicting_attempts = Vec::new();
    assert!(server
        .record_ollama_operation(
            &run,
            &mut conflicting_attempts,
            "profile_create",
            Some(operation.to_string()),
            &conflict,
        )
        .is_none());
    assert!(conflicting_attempts[0].operation_id.is_none());
    assert_eq!(conflicting_attempts[0].state, "failed");
    fixture.join().unwrap();
    server.shutdown();
}
