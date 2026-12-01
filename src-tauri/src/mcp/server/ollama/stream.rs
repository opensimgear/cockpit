use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read},
    time::Duration,
};

const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;
const MAX_TOOL_CALLS: usize = 128;
pub(super) const NDJSON_MEDIA_TYPE: &str = "application/x-ndjson";
const INVALID: &str = "Ollama returned an invalid chat stream.";

#[derive(Debug, Serialize)]
pub(super) struct Message {
    pub(super) role: &'static str,
    pub(super) content: String,
    pub(super) tool_calls: Vec<ToolCall>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct ToolCall {
    pub(super) function: Function,
    #[serde(default, skip_serializing)]
    index: Option<usize>,
}

#[derive(Debug, Deserialize, Serialize)]
pub(super) struct Function {
    pub(super) name: String,
    pub(super) arguments: Map<String, Value>,
    #[serde(default, skip_serializing)]
    index: Option<usize>,
}

#[derive(Deserialize)]
struct Frame {
    done: bool,
    message: Option<Delta>,
}

#[derive(Deserialize)]
struct Delta {
    role: Option<String>,
    #[serde(default)]
    content: String,
    #[serde(default)]
    tool_calls: Vec<ToolCall>,
}

#[cfg(test)]
pub(super) fn exchange(port: u16, body: Value) -> Result<Message, String> {
    read_stream(chat(port, body, Duration::from_secs(180))?.into_reader())
}

pub(super) fn probe_exchange(port: u16, body: Value) -> Result<Message, String> {
    let response = chat(port, body, Duration::from_secs(45))?;
    require_stream_type(response.header("Content-Type"))?;
    read_stream(response.into_reader())
}

pub(super) fn require_stream_type(content_type: Option<&str>) -> Result<(), String> {
    if !content_type
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case(NDJSON_MEDIA_TYPE)
    {
        return Err("The Ollama endpoint did not return a streaming chat response.".into());
    }
    Ok(())
}

pub(super) fn http_agent(timeout: Duration) -> ureq::Agent {
    ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(30))
        .timeout_write(Duration::from_secs(10))
        .timeout(timeout)
        .build()
}

pub(super) fn chat_request(port: u16, mut body: Value) -> Result<(String, Value), String> {
    if port == 0 {
        return Err("The local Ollama port is invalid.".into());
    }
    body.as_object_mut()
        .ok_or(INVALID)?
        .insert("stream".into(), Value::Bool(true));
    Ok((format!("http://127.0.0.1:{port}/api/chat"), body))
}

fn chat(port: u16, body: Value, timeout: Duration) -> Result<ureq::Response, String> {
    let (url, body) = chat_request(port, body)?;
    let response = http_agent(timeout)
        .post(&url)
        .set("Accept", NDJSON_MEDIA_TYPE)
        .send_json(body)
        .map_err(|_| "The local Ollama chat request failed.".to_string())?;
    if response.status() != 200 {
        return Err("The local Ollama chat request failed.".into());
    }
    Ok(response)
}

fn read_stream(reader: impl Read) -> Result<Message, String> {
    read_stream_observed(reader, |_, _| Ok(()))
}

pub(super) fn read_stream_observed(
    reader: impl Read,
    mut observer: impl FnMut(&str, bool) -> Result<(), String>,
) -> Result<Message, String> {
    let mut reader = BufReader::new(reader);
    let mut total = 0;
    let mut result = Message {
        role: "assistant",
        content: String::new(),
        tool_calls: Vec::new(),
    };
    let mut indices = BTreeMap::new();
    loop {
        let mut bytes = Vec::new();
        let count = reader
            .by_ref()
            .take((MAX_FRAME_BYTES + 1) as u64)
            .read_until(b'\n', &mut bytes)
            .map_err(|_| "The local Ollama chat stream could not be read.".to_string())?;
        total += count;
        if count > MAX_FRAME_BYTES || total > MAX_STREAM_BYTES {
            return Err("The local Ollama chat stream exceeded its size limit.".into());
        }
        if count == 0 {
            return Err("The local Ollama chat stream ended before completion.".into());
        }
        if bytes.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let value: Value = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if value.get("error").is_some() {
            return Err("Ollama reported a chat error.".into());
        }
        let frame: Frame = serde_json::from_value(value).map_err(|_| INVALID)?;
        if frame.message.is_none() && !frame.done {
            return Err(INVALID.into());
        }
        if let Some(delta) = frame.message {
            if delta
                .role
                .as_deref()
                .is_some_and(|role| role != "assistant")
            {
                return Err(INVALID.into());
            }
            result.content.push_str(&delta.content);
            for mut call in delta.tool_calls {
                if call.function.name.trim().is_empty() || call.function.name.len() > 512 {
                    return Err(INVALID.into());
                }
                if call.index.is_some()
                    && call.function.index.is_some()
                    && call.index != call.function.index
                {
                    return Err(INVALID.into());
                }
                if let Some(index) = call.function.index.or(call.index) {
                    if index >= MAX_TOOL_CALLS {
                        return Err(INVALID.into());
                    }
                    if let Some(&position) = indices.get(&index) {
                        let previous: &mut ToolCall = &mut result.tool_calls[position];
                        if previous.function.name != call.function.name {
                            return Err(INVALID.into());
                        }
                        for (key, value) in call.function.arguments {
                            if previous
                                .function
                                .arguments
                                .get(&key)
                                .is_some_and(|old| old != &value)
                            {
                                return Err(INVALID.into());
                            }
                            previous.function.arguments.insert(key, value);
                        }
                        continue;
                    }
                    indices.insert(index, result.tool_calls.len());
                }
                if result.tool_calls.len() >= MAX_TOOL_CALLS {
                    return Err(INVALID.into());
                }
                call.index = None;
                call.function.index = None;
                result.tool_calls.push(call);
            }
        }
        observer(&result.content, frame.done)?;
        if frame.done {
            return Ok(result);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    fn parse(frames: &[Value]) -> Result<Message, String> {
        let body = frames
            .iter()
            .map(|value| format!("{value}\n"))
            .collect::<String>();
        read_stream(Cursor::new(body))
    }

    #[test]
    fn observes_cumulative_visible_text_before_terminal_and_ignores_thinking() {
        let input = concat!(
            "{\"message\":{\"content\":\"hello\",\"thinking\":\"private\"},\"done\":false}\n",
            "{\"message\":{\"content\":\" world\"},\"done\":false}\n",
            "{\"done\":true}\n"
        );
        let mut observed = Vec::new();
        let reply = read_stream_observed(Cursor::new(input), |text, done| {
            observed.push((text.to_owned(), done));
            Ok(())
        })
        .unwrap();
        assert_eq!(reply.content, "hello world");
        assert_eq!(
            observed,
            vec![
                ("hello".into(), false),
                ("hello world".into(), false),
                ("hello world".into(), true)
            ]
        );
        let mut observed = Vec::new();
        let error = read_stream_observed(Cursor::new(input), |text, _| {
            observed.push(text.to_owned());
            Err("retired".into())
        })
        .unwrap_err();
        assert_eq!(error, "retired");
        assert_eq!(observed, vec!["hello"]);
    }

    #[test]
    fn assembles_content_and_indexed_tool_arguments() {
        let message = parse(&[
            json!({"message":{"role":"assistant","content":"Hello ","tool_calls":[{"index":0,"function":{"name":"find","arguments":{"query":"wheel"}}}]},"done":false}),
            json!({"message":{"content":"world","tool_calls":[{"index":0,"function":{"name":"find","arguments":{"limit":2}}},{"index":1,"function":{"name":"inspect","arguments":{"id":"a"}}}]},"done":false}),
            json!({"message":{"content":"!"},"done":true}),
        ]).unwrap();
        assert_eq!(message.content, "Hello world!");
        assert_eq!(message.tool_calls.len(), 2);
        assert_eq!(
            message.tool_calls[0].function.arguments,
            json!({"query":"wheel","limit":2})
                .as_object()
                .unwrap()
                .clone()
        );
        assert_eq!(serde_json::to_value(message).unwrap()["role"], "assistant");
    }

    #[test]
    fn rejects_missing_or_malformed_terminal_and_private_errors() {
        for frames in [
            vec![json!({"message":{"content":"partial"},"done":false})],
            vec![json!({"message":{"content":"secret"},"done":"true"})],
            vec![json!({"error":"private provider details", "done":true})],
            vec![json!({"done":false})],
            vec![json!({"message":{"role":"user","content":"secret"},"done":true})],
            vec![
                json!({"message":{"tool_calls":[{"function":{"name":"find","arguments":"private"}}]},"done":true}),
            ],
        ] {
            let error = parse(&frames).err().expect("protocol must fail");
            assert!(!error.contains("private"));
            assert!(!error.contains("secret"));
        }
        assert!(read_stream(Cursor::new(b"not-json\n")).is_err());
        assert!(read_stream(Cursor::new(Vec::<u8>::new())).is_err());
    }

    #[test]
    fn accepts_terminal_only_and_unindexed_calls() {
        assert!(parse(&[json!({"done":true})]).unwrap().content.is_empty());
        let message = parse(&[
            json!({"message":{"tool_calls":[{"function":{"name":"a","arguments":{}}}]},"done":false}),
            json!({"message":{"tool_calls":[{"function":{"name":"b","arguments":{}}}]},"done":true}),
        ]).unwrap();
        assert_eq!(message.tool_calls[1].function.name, "b");
    }

    #[test]
    fn merges_native_function_indices_and_rejects_conflicting_indices() {
        let message = parse(&[
            json!({"message":{"tool_calls":[{"function":{"index":0,"name":"find","arguments":{"query":"wheel"}}}]},"done":false}),
            json!({"message":{"tool_calls":[{"function":{"index":0,"name":"find","arguments":{"limit":2}}}]},"done":true}),
        ]).unwrap();
        assert_eq!(message.tool_calls.len(), 1);
        assert_eq!(message.tool_calls[0].function.arguments["limit"], 2);
        let serialized = serde_json::to_value(message).unwrap();
        assert!(serialized["tool_calls"][0]["function"]
            .get("index")
            .is_none());
        assert!(parse(&[json!({"message":{"tool_calls":[{"index":1,"function":{"index":0,"name":"find","arguments":{}}}]},"done":true})]).is_err());
    }

    #[test]
    fn bounds_frames_and_rejects_conflicting_call_fragments() {
        assert!(read_stream(Cursor::new(vec![b' '; MAX_FRAME_BYTES + 1])).is_err());
        // Even ignored blank frames count toward the aggregate transport limit.
        let mut blank_frames = vec![b' '; MAX_STREAM_BYTES + 1];
        for offset in (0..blank_frames.len()).step_by(64 * 1024) {
            blank_frames[offset] = b'\n';
        }
        assert!(read_stream(Cursor::new(blank_frames)).is_err());
        assert!(parse(&[
            json!({"message":{"tool_calls":[{"index":0,"function":{"name":"a","arguments":{"x":1}}}]},"done":false}),
            json!({"message":{"tool_calls":[{"index":0,"function":{"name":"a","arguments":{"x":2}}}]},"done":true}),
        ]).is_err());
    }

    #[test]
    fn rejects_invalid_request_without_network_access() {
        assert!(exchange(0, json!({})).is_err());
        assert!(exchange(1, Value::Null).is_err());
    }

    #[test]
    fn wire_posts_native_streaming_request_and_reads_split_frames() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut request = Vec::new();
            let mut byte = [0];
            while !request.ends_with(b"\r\n\r\n") {
                socket.read_exact(&mut byte).unwrap();
                request.push(byte[0]);
            }
            let header = String::from_utf8(request).unwrap();
            assert!(header.starts_with("POST /api/chat HTTP/1.1\r\n"));
            let length = header
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap();
            let mut body = vec![0; length];
            socket.read_exact(&mut body).unwrap();
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap()["stream"],
                true
            );
            let payload = b"{\"message\":{\"content\":\"a\"},\"done\":false}\n{\"message\":{\"content\":\"b\"},\"done\":true}\n";
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/x-ndjson\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", payload.len()).unwrap();
            for fragment in payload.chunks(3) {
                socket.write_all(fragment).unwrap();
            }
        });
        assert_eq!(
            exchange(port, json!({"model":"test","stream":false}))
                .unwrap()
                .content,
            "ab"
        );
        server.join().unwrap();
    }
}
