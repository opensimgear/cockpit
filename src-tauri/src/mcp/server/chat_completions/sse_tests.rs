use super::*;
use serde_json::json;
use std::io::{BufReader, Cursor, Read};

struct FragmentedReader<'a> {
    bytes: &'a [u8],
    interrupt_once: bool,
}

impl Read for FragmentedReader<'_> {
    fn read(&mut self, output: &mut [u8]) -> std::io::Result<usize> {
        if std::mem::take(&mut self.interrupt_once) {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        if self.bytes.is_empty() || output.is_empty() {
            return Ok(0);
        }
        output[0] = self.bytes[0];
        self.bytes = &self.bytes[1..];
        Ok(1)
    }
}

fn parse(input: &str) -> Result<Message, String> {
    read_stream(Cursor::new(input.as_bytes()), |_| Ok(()))
}

#[test]
fn assembles_text_and_fragmented_tool_calls_in_index_order() {
    let response = parse(concat!(
        ": keepalive\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"A 🛞\"},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"id\":\"call_b\",\"type\":\"function\",\"function\":{\"name\":\"lookup\",\"arguments\":\"{\\\"id\\\":\"}},{\"index\":0,\"id\":\"call_a\",\"type\":\"function\",\"function\":{\"name\":\"inspect\",\"arguments\":\"{\\\"deep\\\":\"}}]},\"finish_reason\":null}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":1,\"function\":{\"name\":\"_profile\",\"arguments\":\"42}\"}},{\"index\":0,\"function\":{\"name\":\"_device\",\"arguments\":\"true}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
        "data: [DONE]\n\n"
    ))
    .unwrap();
    assert_eq!(response.content, "A 🛞");
    assert_eq!(response.tool_calls.len(), 2);
    assert_eq!(response.tool_calls[0].id, "call_a");
    assert_eq!(response.tool_calls[0].name, "inspect_device");
    assert_eq!(
        response.tool_calls[0].arguments,
        *json!({"deep":true}).as_object().unwrap()
    );
    assert_eq!(response.tool_calls[1].id, "call_b");
    assert_eq!(response.tool_calls[1].name, "lookup_profile");
    assert_eq!(
        response.tool_calls[1].arguments,
        *json!({"id":42}).as_object().unwrap()
    );
}

#[test]
fn permits_usage_only_frames_and_delivers_each_text_fragment() {
    let mut visible = Vec::new();
    let reply = read_stream(
        Cursor::new(
            b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"hello\"},\"finish_reason\":null}]}\n\ndata: {\"choices\":[],\"usage\":{\"total_tokens\":1}}\n\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        ),
        |part| {
            visible.push(part.to_owned());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(reply.content, "hello");
    assert_eq!(visible, ["hello"]);
}

#[test]
fn reads_event_boundaries_and_utf8_split_across_transport_chunks() {
    let input = "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"🛞\"},\"finish_reason\":null}]}\r\n\r\ndata: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\r\n\r\ndata: [DONE]\r\n\r\n";
    let response = read_stream(
        BufReader::with_capacity(
            2,
            FragmentedReader {
                bytes: input.as_bytes(),
                interrupt_once: false,
            },
        ),
        |_| Ok(()),
    )
    .unwrap();
    assert_eq!(response.content, "🛞");
}

#[test]
fn accepts_a_leading_bom_and_all_sse_line_endings_when_fragmented() {
    let input = concat!(
        "\u{feff}data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"one\"},\"finish_reason\":null}]}\r\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\" two\"},\"finish_reason\":null}]}\r\n\r\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\" three\"},\"finish_reason\":\"stop\"}]}\n\n",
        "data: [DONE]\r\r",
    );
    let mut fragments = Vec::new();
    let response = read_stream(
        BufReader::with_capacity(
            2,
            FragmentedReader {
                bytes: input.as_bytes(),
                interrupt_once: true,
            },
        ),
        |text| {
            fragments.push(text.to_owned());
            Ok(())
        },
    )
    .unwrap();
    assert_eq!(fragments, ["one", " two", " three"]);
    assert_eq!(response.content, "one two three");
}

#[test]
fn rejects_nonzero_choices_duplicate_ids_missing_done_and_unfinished_calls() {
    for input in [
        "data: {\"choices\":[{\"index\":1,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"function\":{\"name\":\"a\",\"arguments\":\"{}\"}},{\"index\":1,\"id\":\"call_a\",\"function\":{\"name\":\"b\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"length\"}]}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"function\":{\"name\":\"a\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_a\",\"function\":{\"name\":\"a\",\"arguments\":\"{\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\ndata: [DONE]\n\n",
    ] {
        assert!(parse(input).is_err(), "accepted {input}");
    }
}

#[test]
fn rejects_malformed_events_truncation_and_oversized_frames_without_echoing_data() {
    for input in [
        "data: {\"provider-secret\":\"never echo\"}\n\ndata: [DONE]\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
        "data: {\"choices\":[{\"index\":0,\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]",
    ] {
        let error = parse(input).err().unwrap();
        assert!(!error.contains("provider-secret"));
        assert!(!error.contains("never echo"));
    }
    let oversized = format!("data: {}\n\n", " ".repeat(MAX_FRAME_BYTES));
    assert!(parse(&oversized).is_err());
}

#[test]
fn propagates_text_consumer_failure_without_reading_more_events() {
    let mut frames = 0;
    let result = read_stream(
        Cursor::new(b"data: {\"choices\":[{\"index\":0,\"delta\":{\"content\":\"x\"},\"finish_reason\":null}]}\n\ndata: [DONE]\n\n"),
        |_| {
            frames += 1;
            Err("retired".into())
        },
    );
    assert_eq!(result.err().unwrap(), "retired");
    assert_eq!(frames, 1);
}
