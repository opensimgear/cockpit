use super::*;
use crate::gateways::GatewayManager;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Cursor, Write},
    net::TcpListener,
    thread::{self, JoinHandle},
};

fn endpoint(
    method: &'static str,
    path: &'static str,
    content_type: &'static str,
    body: Value,
    inspect: impl FnOnce(Value) + Send + 'static,
) -> (u16, JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert_eq!(line, format!("{method} {path} HTTP/1.1\r\n"));
        let mut length = 0;
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':') {
                if name.eq_ignore_ascii_case("content-length") {
                    length = value.trim().parse().unwrap();
                }
            }
        }
        let mut request = vec![0; length];
        reader.read_exact(&mut request).unwrap();
        if length == 0 {
            inspect(Value::Null);
        } else {
            inspect(serde_json::from_slice(&request).unwrap());
        }
        let response = format!("{body}\n");
        write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
    });
    (port, worker)
}

fn server() -> Arc<Server> {
    Server::open(Arc::new(GatewayManager::mcp_test_manager()), None)
}

#[test]
fn ollama_model_discovery_returns_only_sorted_model_names_to_mcp() {
    let server = server();
    let (port, worker) = endpoint(
        "GET",
        "/api/tags",
        "application/json",
        json!({
            "models":[{"name":"z","details":{"unrelated":"private"}},{"name":"a"},{"name":"z"}]
        }),
        |request| assert!(request.is_null()),
    );
    let listed = server.tools.call(
        "assistant_ollama_models",
        json!({"port":port}),
        "readiness-fixture",
    );
    assert_eq!(listed["ok"], true, "{listed}");
    assert_eq!(listed["data"], json!({"models":["a","z"]}));
    worker.join().unwrap();
    server.shutdown();
}

#[test]
fn ollama_probe_requires_a_real_streamed_tool_call_and_never_dispatches_it() {
    let server = server();
    let frame = json!({"done":true,"message":{"role":"assistant","tool_calls":[{
        "function":{"name":CHECK_TOOL,"arguments":{}}
    }]}});
    let (port, worker) = endpoint(
        "POST",
        "/api/chat",
        "application/x-ndjson; charset=UTF-8",
        frame.clone(),
        |request| {
            assert_eq!(request["stream"], true);
            assert_eq!(request["model"], "tool-model");
            assert_eq!(request["tools"].as_array().unwrap().len(), 1);
            assert_eq!(request["tools"][0]["function"]["name"], CHECK_TOOL);
            assert_eq!(request["messages"].as_array().unwrap().len(), 2);
            assert_eq!(request["options"]["num_predict"], 128);
        },
    );
    let operation = uuid::Uuid::new_v4().to_string();
    let result = server.tools.call(
        "assistant_ollama_probe",
        json!({"port":port,"model":"tool-model","operationId":operation}),
        "readiness-fixture",
    );
    assert_eq!(result["ok"], true, "{result}");
    assert_eq!(
        result["data"],
        json!({"model":"tool-model","streaming":true,"tools":true})
    );
    worker.join().unwrap();

    let (port, worker) = endpoint("POST", "/api/chat", "application/json", frame, |_| {});
    assert!(server
        .ollama_probe(port, "tool-model")
        .unwrap_err()
        .contains("streaming chat response"));
    worker.join().unwrap();
    let (port, worker) = endpoint(
        "POST",
        "/api/chat",
        "application/x-ndjson",
        json!({"done":true,"message":{"role":"assistant","content":"Plain text only"}}),
        |_| {},
    );
    assert!(server
        .ollama_probe(port, "tool-model")
        .unwrap_err()
        .contains("expected streaming tool call"));
    worker.join().unwrap();
    server.shutdown();
}

#[test]
fn ollama_checks_validate_ports_model_names_and_response_budgets() {
    let server = server();
    let denied = server.tools.call(
        "assistant_ollama_probe",
        json!({"port":11434,"model":"model","operationId":uuid::Uuid::new_v4()}),
        &format!(
            "{}{}",
            crate::mcp_tools::ASSISTANT_RUN_PREFIX,
            uuid::Uuid::new_v4()
        ),
    );
    assert_eq!(denied["error"]["code"], "access_denied");
    assert!(server.ollama_models(80).is_err());
    assert!(server.ollama_probe(11434, " ").is_err());
    let existing = server.ollama_readiness.lock().unwrap();
    assert!(server
        .ollama_models(11434)
        .unwrap_err()
        .contains("already running"));
    assert!(server
        .ollama_probe(11434, "model")
        .unwrap_err()
        .contains("already running"));
    drop(existing);
    assert!(decode_models(Cursor::new(vec![b' '; MAX_MODEL_LIST_BYTES + 1])).is_err());
    assert!(decode_models(Cursor::new(b"not-json")).is_err());
    let invalid = json!({"models":[{"name":" forged "}]});
    assert!(decode_models(Cursor::new(invalid.to_string())).is_err());
    let too_many = json!({"models":vec![json!({"name":"model"}); MAX_MODELS + 1]});
    assert!(decode_models(Cursor::new(too_many.to_string())).is_err());
    assert!(decode_models(Cursor::new(br#"{"models":[]}"#))
        .unwrap()
        .models
        .is_empty());
    server.shutdown();
}
