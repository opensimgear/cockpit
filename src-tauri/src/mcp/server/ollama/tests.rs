use super::*;
use crate::{gateways::GatewayManager, mcp_tools::OperationPhase};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::Duration,
};

fn receive(socket: &mut TcpStream) -> Value {
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut socket = BufReader::new(socket);
    let mut line = String::new();
    socket.read_line(&mut line).unwrap();
    assert_eq!(line, "POST /api/chat HTTP/1.1\r\n");
    let mut length = 0;
    loop {
        line.clear();
        assert_ne!(socket.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap();
            }
        }
    }
    let mut body = vec![0; length];
    socket.read_exact(&mut body).unwrap();
    serde_json::from_slice(&body).unwrap()
}

fn respond(socket: &mut TcpStream, frames: &[Value]) {
    let payload: String = frames.iter().map(|frame| format!("{frame}\n")).collect();
    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
}

fn calls(calls: &[(&str, Value)]) -> Value {
    let calls = calls.iter().enumerate().map(|(index, (name, args))| {
        json!({"function":{"index":index,"name":name,"arguments":args}})
    }).collect::<Vec<_>>();
    json!({"message":{"role":"assistant","content":"","tool_calls":calls},"done":true})
}

fn tool_results(body: &Value) -> Vec<Value> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| serde_json::from_str(message["content"].as_str().unwrap()).unwrap())
        .collect()
}

#[tokio::test]
async fn ollama_discovers_then_executes_the_exact_advertised_native_tool() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let operation = Uuid::new_v4();
    let unadvertised = Uuid::new_v4();
    let fixture = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        assert_eq!(request["stream"], true);
        assert_eq!(request["model"], "fixture");
        assert_eq!(request["messages"][1]["content"], "Build a profile");
        assert!(!request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|tool| tool["function"]["name"] == "profile_create"));
        respond(
            &mut socket,
            &[calls(&[
                (DISCOVER, json!({"prefix":"profile_"})),
                (DISCOVER, json!({"name":"profile_create"})),
                (
                    "profile_create",
                    json!({"operationId":unadvertised,"name":"Unadvertised write"}),
                ),
            ])],
        );

        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        let results = tool_results(&request);
        assert!(results[0]["catalogue"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .all(|tool| { tool["name"].as_str().unwrap().starts_with("profile_") }));
        assert_eq!(results[1]["availableNextRound"], "profile_create");
        assert_eq!(results[2]["ok"], false);
        let definitions = request["tools"].as_array().unwrap();
        let create = definitions
            .iter()
            .find(|tool| tool["function"]["name"] == "profile_create")
            .unwrap();
        assert!(create["function"]["parameters"]["required"]
            .as_array()
            .unwrap()
            .contains(&json!("operationId")));
        respond(
            &mut socket,
            &[calls(&[(
                "profile_create",
                json!({"operationId":operation,"name":"Ollama transport fixture"}),
            )])],
        );

        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        assert_eq!(tool_results(&request).last().unwrap()["ok"], true);
        respond(
            &mut socket,
            &[
                json!({"message":{"role":"assistant","content":"Profile "},"done":false}),
                json!({"message":{"role":"assistant","content":"created."},"done":true}),
            ],
        );
    });

    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let answer = server
        .ask_ollama(request, port, " fixture ", " Build a profile ")
        .await
        .unwrap();
    assert_eq!(answer.text, "Profile created.");
    assert_eq!(answer.operations.len(), 1);
    assert_eq!(
        answer.operations[0].operation_id,
        Some(operation.to_string())
    );
    assert_eq!(answer.operations[0].state, "completed");
    let run = server.ollama.lock().unwrap().as_ref().unwrap().run.clone();
    assert!(server
        .assistant_operation_receipt(&run, unadvertised)
        .is_none());
    assert_eq!(
        server
            .assistant_operation_receipt(&run, operation)
            .unwrap()
            .phase,
        OperationPhase::Completed
    );
    assert!(server.stop_ollama(request, None));
    assert!(server.check_provider_run(&run).is_err());
    fixture.join().unwrap();
    server.shutdown();
}

#[tokio::test]
async fn stop_only_retires_the_matching_turn_and_bad_input_does_not_replace_it() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let first = Uuid::new_v4();
    let run = server.begin_ollama(first).unwrap();
    assert!(server.begin_ollama(first).is_err());
    assert!(server
        .ask_ollama(Uuid::new_v4(), 80, "fixture", "prompt")
        .await
        .is_err());
    assert!(server
        .ask_ollama(Uuid::new_v4(), 11434, "fixture\nmodel", "prompt")
        .await
        .is_err());
    assert!(server
        .ask_ollama(Uuid::new_v4(), 11434, "fixture", " ")
        .await
        .is_err());
    assert!(server.check_provider_run(&run).is_ok());

    let next = Uuid::new_v4();
    let replacement = server.begin_ollama(next).unwrap();
    assert!(!server.stop_ollama(first, None));
    assert!(server.check_provider_run(&run).is_err());
    assert!(server.check_provider_run(&replacement).is_ok());
    assert!(server.stop_ollama(next, None));
    assert!(!server.stop_ollama(next, None));
    assert!(server.check_provider_run(&replacement).is_err());
    server.shutdown();
}

#[tokio::test]
async fn late_cleanup_cannot_retire_a_new_run_with_a_reused_request_id() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (arrived, wait_for_request) = tokio::sync::oneshot::channel();
    let (finish, wait_to_reply) = std::sync::mpsc::channel();
    let fixture = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        receive(&mut socket);
        arrived.send(()).unwrap();
        wait_to_reply.recv_timeout(Duration::from_secs(5)).unwrap();
        respond(&mut socket, &[json!({"error":"fixture failure"})]);
    });

    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let worker = server.clone();
    let turn =
        tokio::spawn(async move { worker.ask_ollama(request, port, "fixture", "prompt").await });
    tokio::time::timeout(Duration::from_secs(5), wait_for_request)
        .await
        .unwrap()
        .unwrap();
    assert!(server.stop_ollama(request, None));
    let replacement = server.begin_ollama(request).unwrap();
    finish.send(()).unwrap();
    assert!(turn.await.unwrap().is_err());
    assert!(server.check_provider_run(&replacement).is_ok());
    assert!(server.stop_ollama(request, None));
    fixture.join().unwrap();
    server.shutdown();
}

#[tokio::test]
async fn retired_provider_results_report_native_effects_that_committed() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_ollama(request).unwrap();
    let operation = Uuid::new_v4().to_string();
    let result = server
        .call_assistant_provider(
            &run,
            ProviderToolCall {
                name: "profile_create".into(),
                call_id: "committing-write".into(),
                arguments: json!({"operationId":operation,"name":"Retired Ollama effect"})
                    .as_object()
                    .unwrap()
                    .clone(),
            },
        )
        .await
        .unwrap();
    assert_eq!(result.result["ok"], true);
    assert!(server.stop_ollama(request, None));

    let retired = Err(ProviderToolError::Retired);
    let mut effects = Vec::new();
    for id in [&operation, &operation, &Uuid::new_v4().to_string()] {
        server.record_ollama_operation(
            &run,
            &mut effects,
            "profile_create",
            Some(id.clone()),
            &retired,
        );
    }
    assert_eq!(effects.len(), 1);
    assert_eq!(effects[0].operation_id.as_deref(), Some(operation.as_str()));
    assert_eq!(effects[0].state, "completed");
    server.shutdown();
}
