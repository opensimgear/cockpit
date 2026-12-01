use super::*;
use crate::{gateways::GatewayManager, mcp_tools::OperationPhase};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::Duration,
};

pub(super) fn receive(socket: &mut TcpStream) -> Value {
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

pub(super) fn respond(socket: &mut TcpStream, frames: &[Value]) {
    let payload: String = frames.iter().map(|frame| format!("{frame}\n")).collect();
    write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
}

pub(super) fn assert_connection_closed(socket: &mut TcpStream) {
    use std::io::ErrorKind::{ConnectionAborted, ConnectionReset};
    match socket.read(&mut [0u8; 1]) {
        Ok(0) => {}
        Err(error) if matches!(error.kind(), ConnectionReset | ConnectionAborted) => {}
        result => panic!("Stop must close the unanswered request: {result:?}"),
    }
}

pub(super) fn calls(calls: &[(&str, Value)]) -> Value {
    let calls = calls.iter().enumerate().map(|(index, (name, args))| {
        json!({"function":{"index":index,"name":name,"arguments":args}})
    }).collect::<Vec<_>>();
    json!({"message":{"role":"assistant","content":"","tool_calls":calls},"done":true})
}

pub(super) fn tool_results(body: &Value) -> Vec<Value> {
    body["messages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|message| message["role"] == "tool")
        .map(|message| serde_json::from_str(message["content"].as_str().unwrap()).unwrap())
        .collect()
}

#[tokio::test]
async fn ollama_places_bounded_plain_text_history_before_the_current_prompt() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        let messages = request["messages"].as_array().unwrap();
        assert_eq!(messages.len(), 6);
        assert_eq!(messages[0]["role"], "system");
        assert_eq!(
            messages[1],
            json!({"role":"user","content":"first question"})
        );
        assert_eq!(
            messages[2],
            json!({"role":"assistant","content":"first answer"})
        );
        assert_eq!(
            messages[3],
            json!({"role":"user","content":"second question"})
        );
        assert_eq!(
            messages[4],
            json!({"role":"assistant","content":"second answer"})
        );
        assert_eq!(
            messages[5],
            json!({"role":"user","content":"current question"})
        );
        respond(
            &mut socket,
            &[json!({"message":{"role":"assistant","content":"done"},"done":true})],
        );
    });

    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let history = vec![
        HistoryTurn {
            prompt: "first question".into(),
            text: "first answer".into(),
        },
        HistoryTurn {
            prompt: "second question".into(),
            text: "second answer".into(),
        },
    ];
    let answer = server
        .ask_ollama_with_history(
            Uuid::new_v4(),
            port,
            "fixture",
            "current question",
            &history,
        )
        .await
        .unwrap();
    assert_eq!(answer.text, "done");
    fixture.join().unwrap();
    server.shutdown();
}

#[test]
fn ollama_history_rejects_excess_pairs_and_oversized_individual_or_aggregate_text() {
    let make = |_count: usize| HistoryTurn {
        prompt: "p".into(),
        text: "a".into(),
    };
    let too_many = (0..=MAX_HISTORY_TURNS).map(make).collect::<Vec<_>>();
    assert!(validate_history(&too_many).is_err());

    let oversized_prompt = vec![HistoryTurn {
        prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES + 1),
        text: "a".into(),
    }];
    assert!(validate_history(&oversized_prompt).is_err());

    let aggregate = vec![
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
        HistoryTurn {
            prompt: "p".repeat(MAX_HISTORY_ITEM_BYTES),
            text: "a".into(),
        },
    ];
    assert!(validate_history(&aggregate).is_err());

    assert!(serde_json::from_value::<HistoryTurn>(json!({
        "prompt":"question", "text":"answer", "toolCalls":[]
    }))
    .is_err());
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

#[test]
fn ollama_stop_records_the_exact_request_before_the_ask_worker_starts() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let active = server.begin_ollama(Uuid::new_v4()).unwrap();
    let waiting = Uuid::new_v4();
    assert!(server.cancel_ollama(waiting));
    assert!(server.cancel_ollama(waiting));
    assert!(matches!(server.begin_ollama(waiting), Err(message) if message == STOPPED));
    assert!(server.check_provider_run(&active).is_ok());

    let next = Uuid::new_v4();
    let replacement = server.begin_ollama(next).unwrap();
    assert!(server.cancel_ollama(next));
    assert!(server.check_provider_run(&replacement).is_err());
    assert!(matches!(server.begin_ollama(next), Err(message) if message == STOPPED));
    server.shutdown();
}

#[tokio::test]
async fn late_cleanup_cannot_retire_a_new_run_and_retained_ids_cannot_be_reused() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let (arrived, wait_for_request) = tokio::sync::oneshot::channel();
    let fixture = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        receive(&mut socket);
        arrived.send(()).unwrap();
        assert_connection_closed(&mut socket);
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
    assert!(server.begin_ollama(request).is_err());
    let replacement_request = Uuid::new_v4();
    let replacement = server.begin_ollama(replacement_request).unwrap();
    let settled = tokio::time::timeout(Duration::from_secs(2), turn).await;
    assert_eq!(
        server.provider_exchanges.available_permits(),
        super::super::MAX_PROVIDER_EXCHANGES,
        "Stop releases capacity before returning the turn outcome",
    );
    assert_eq!(
        settled
            .expect("Stop must settle before the fixture sends its reply")
            .unwrap()
            .err()
            .as_deref(),
        Some(STOPPED),
    );
    assert!(server.check_provider_run(&replacement).is_ok());
    assert!(server.stop_ollama(replacement_request, None));
    fixture.join().unwrap();
    let _all_workers = tokio::time::timeout(
        Duration::from_secs(5),
        server
            .provider_exchanges
            .acquire_many(super::super::MAX_PROVIDER_EXCHANGES as u32),
    )
    .await
    .unwrap()
    .unwrap();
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
        let _ = server.record_ollama_operation(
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

#[tokio::test]
async fn selected_tool_progress_preserves_native_answer_and_hides_unoffered_calls() {
    use std::sync::mpsc;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let fixture = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        receive(&mut socket);
        respond(
            &mut socket,
            &[calls(&[
                ("not_offered", json!({})),
                ("profile_status", json!({})),
            ])],
        );
        let (mut socket, _) = listener.accept().unwrap();
        let request = receive(&mut socket);
        assert_eq!(tool_results(&request).len(), 2);
        respond(
            &mut socket,
            &[json!({"message":{"content":"complete"},"done":true})],
        );
    });
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_ollama(request).unwrap();
    let (send, received) = mpsc::channel();
    let channel = tauri::ipc::Channel::new(move |body| {
        send.send(body.deserialize::<Value>()?).unwrap();
        Ok(())
    });
    let answer = server
        .finish_ollama(run, request, port, "fixture", "status", &[], Some(channel))
        .await
        .unwrap();
    assert_eq!(answer.text, "complete");
    let events: Vec<_> = received.try_iter().collect();
    let tools: Vec<_> = events
        .iter()
        .filter(|event| event.get("tool").is_some())
        .collect();
    assert_eq!(tools.len(), 2);
    assert_eq!(tools[0]["tool"], "profile_status");
    assert_eq!(tools[0]["kind"], "tool-started");
    assert_eq!(tools[1]["kind"], "tool-finished");
    assert_eq!(tools[1]["state"], "completed");
    assert_eq!(
        events
            .iter()
            .filter(|event| event["kind"] == "round-started")
            .count(),
        2
    );
    fixture.join().unwrap();
    server.shutdown();
}
#[test]
fn ollama_progress_distinguishes_native_approval_and_unconfirmed_outcomes() {
    let approval = json!({"ok":true,"data":{"state":"awaiting-approval"}});
    assert_eq!(operation_state(&approval), "awaiting-approval");

    for (code, state) in [
        ("outcome_pending", "pending"),
        ("outcome_uncertain", "uncertain"),
        ("native_failure", "uncertain"),
        ("response_limit", "uncertain"),
        ("invalid_arguments", "failed"),
    ] {
        let result = json!({"ok":false,"error":{"code":code}});
        assert_eq!(operation_state(&result), state);
    }
}
