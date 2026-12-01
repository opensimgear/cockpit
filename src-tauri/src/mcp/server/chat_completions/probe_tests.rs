use super::*;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    thread,
};

const FIXTURE_KEY: &str = "fixture-key-used-only-on-loopback";

fn receive(socket: &mut TcpStream) -> Value {
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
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
    assert_eq!(headers[0], "POST /example/v1/chat/completions HTTP/1.1\r\n");
    assert!(headers.iter().any(|line| line
        .trim()
        .eq_ignore_ascii_case(&format!("Authorization: Bearer {FIXTURE_KEY}"))));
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
    assert!(!String::from_utf8_lossy(&body).contains(FIXTURE_KEY));
    serde_json::from_slice(&body).unwrap()
}

fn serve_probe(reply: impl FnOnce(TcpStream) + Send + 'static) -> (String, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/example/v1/", listener.local_addr().unwrap());
    let server = thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let body = receive(&mut socket);
        assert_eq!(body["model"], "fixture-model");
        assert_eq!(body["stream"], true);
        assert_eq!(body["tool_choice"]["function"]["name"], CHECK_TOOL);
        assert_eq!(body["tools"][0]["function"]["name"], CHECK_TOOL);
        reply(socket);
    });
    (endpoint, server)
}

fn send(mut socket: TcpStream, status: &str, media: &str, body: &str) {
    write!(socket, "HTTP/1.1 {status}\r\nContent-Type: {media}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
}

fn tool_stream(argument: &str) -> String {
    let frames = [
        json!({"choices":[{"index":0,"delta":{"role":"assistant","tool_calls":[
            {"index":0,"id":"call_probe","type":"function","function":{"name":CHECK_TOOL,"arguments":"{"}}
        ]},"finish_reason":null}]}),
        json!({"choices":[{"index":0,"delta":{"tool_calls":[
            {"index":0,"function":{"arguments":argument}}
        ]},"finish_reason":null}]}),
        json!({"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}),
    ];
    format!(
        "{}data: [DONE]\n\n",
        frames
            .iter()
            .map(|frame| format!("data: {frame}\n\n"))
            .collect::<String>()
    )
}

#[test]
fn accepts_a_streamed_native_tool_probe_at_the_configured_path() {
    let (endpoint, fixture) = serve_probe(|socket| {
        send(
            socket,
            "200 OK",
            "text/event-stream; charset=utf-8",
            &tool_stream("}"),
        );
    });
    let result = probe(&endpoint, "fixture-model", FIXTURE_KEY).unwrap();
    fixture.join().unwrap();
    assert_eq!(
        serde_json::to_value(result).unwrap(),
        json!({"model":"fixture-model","streaming":true,"tools":true})
    );
}

#[test]
fn refuses_cleartext_remote_destinations_and_embedded_authority() {
    for rejected in [
        "http://example.test/v1",
        "http://localhost/v1",
        "http://[::2]/v1",
        "https://user:pass@example.test/v1",
        "https://@example.test/v1",
        "https://example.test/v1?token=x",
        "https://example.test/v1#x",
        "https://example.test\\v1",
        "file:///example/v1",
    ] {
        assert!(completion_url(rejected).is_err(), "{rejected}");
    }
    for (input, expected) in [
        (
            "https://example.test/v1",
            "https://example.test/v1/chat/completions",
        ),
        ("http://[::1]:4321/", "http://[::1]:4321/chat/completions"),
    ] {
        assert_eq!(completion_url(input).unwrap().as_str(), expected);
    }
}

#[test]
fn refuses_redirects_to_other_destinations() {
    let destination = TcpListener::bind("127.0.0.1:0").unwrap();
    let location = format!("http://{}/stolen", destination.local_addr().unwrap());
    let (endpoint, fixture) = serve_probe(move |mut socket| {
        write!(socket, "HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
    });
    assert!(probe(&endpoint, "fixture-model", FIXTURE_KEY).is_err());
    fixture.join().unwrap();
    destination.set_nonblocking(true).unwrap();
    assert_eq!(
        destination.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}

#[test]
fn rejects_invalid_probe_results_without_reflecting_remote_content() {
    for (status, media, body) in [
        (
            "401 Unauthorized",
            "application/json",
            FIXTURE_KEY.to_owned(),
        ),
        ("200 OK", "application/json", tool_stream("}")),
        ("200 OK", "text/event-stream", tool_stream("\"secret\":1}")),
        (
            "200 OK",
            "text/event-stream",
            format!("data: {{\"error\":\"{FIXTURE_KEY}\"}}\n\n"),
        ),
    ] {
        let (endpoint, fixture) = serve_probe(move |socket| send(socket, status, media, &body));
        let error = probe(&endpoint, "fixture-model", FIXTURE_KEY)
            .err()
            .unwrap();
        fixture.join().unwrap();
        assert!(!error.contains(FIXTURE_KEY));
        assert!(!error.contains("\"secret\""));
    }
}

#[test]
fn rejects_invalid_model_and_key_before_connecting() {
    let destination = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", destination.local_addr().unwrap());
    assert!(probe(&endpoint, "\n", FIXTURE_KEY).is_err());
    assert!(probe(&endpoint, "fixture-model", "a\r\nInjected: header").is_err());
    assert!(probe(&endpoint, "fixture-model", "").is_err());
    destination.set_nonblocking(true).unwrap();
    assert_eq!(
        destination.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
}
