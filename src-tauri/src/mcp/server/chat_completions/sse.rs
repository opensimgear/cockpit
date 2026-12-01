use serde_json::{Map, Value};
use std::io::BufRead;

const MAX_FRAME_BYTES: usize = 1024 * 1024;
const MAX_STREAM_BYTES: usize = 8 * 1024 * 1024;
const MAX_CONTENT_BYTES: usize = 2 * 1024 * 1024;
const MAX_TOOL_CALLS: usize = 128;
const MAX_TOOL_NAME_BYTES: usize = 512;
const MAX_TOOL_ID_BYTES: usize = 128;
const MAX_TOOL_ARGUMENT_BYTES: usize = 1024 * 1024;
const INVALID: &str = "The provider returned an invalid streaming response.";

pub(in crate::mcp) struct Message {
    pub(in crate::mcp) content: String,
    pub(in crate::mcp) tool_calls: Vec<ToolCall>,
}

pub(in crate::mcp) struct ToolCall {
    pub(in crate::mcp) id: String,
    pub(in crate::mcp) name: String,
    pub(in crate::mcp) arguments: Map<String, Value>,
}

#[derive(Default)]
struct PartialToolCall {
    id: Option<String>,
    name: String,
    arguments: String,
}

#[derive(serde::Deserialize)]
struct ResponseChunk {
    choices: Vec<Choice>,
    usage: Option<Value>,
}

#[derive(serde::Deserialize)]
struct Choice {
    index: u64,
    delta: Option<Delta>,
    finish_reason: Option<String>,
}

#[derive(serde::Deserialize)]
struct Delta {
    role: Option<String>,
    content: Option<String>,
    tool_calls: Option<Vec<ToolCallDelta>>,
}

#[derive(serde::Deserialize)]
struct ToolCallDelta {
    index: usize,
    id: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    function: Option<FunctionDelta>,
}

#[derive(serde::Deserialize)]
struct FunctionDelta {
    name: Option<String>,
    arguments: Option<String>,
}

pub(super) fn read_stream(
    reader: impl BufRead,
    mut on_text: impl FnMut(&str) -> Result<(), String>,
) -> Result<Message, String> {
    let mut reader = reader;
    let mut total_bytes = 0usize;
    let mut line = Vec::new();
    let mut skip_lf = false;
    let mut first_line = true;
    let mut event = Vec::new();
    let mut content = String::new();
    let mut calls: Vec<PartialToolCall> = Vec::new();
    let mut finish_reason = None;
    let mut done = false;

    while !done {
        if !read_line(&mut reader, &mut line, &mut total_bytes, &mut skip_lf)? {
            return Err("The provider response ended before completion.".into());
        }
        let line = if std::mem::take(&mut first_line) {
            line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&line)
        } else {
            &line
        };
        if line.is_empty() {
            if !event.is_empty() {
                process_event(
                    &event,
                    &mut content,
                    &mut calls,
                    &mut finish_reason,
                    &mut on_text,
                    &mut done,
                )?;
                event.clear();
            }
        } else if line[0] != b':' {
            let text = std::str::from_utf8(line).map_err(|_| INVALID)?;
            let (field, value) = text.split_once(':').unwrap_or((text, ""));
            let value = value.strip_prefix(' ').unwrap_or(value);
            if field == "data" {
                if !event.is_empty() {
                    event.push(b'\n');
                }
                if event.len().saturating_add(value.len()) > MAX_FRAME_BYTES {
                    return Err("The provider response exceeded its frame limit.".into());
                }
                event.extend_from_slice(value.as_bytes());
            }
        }
    }

    let tool_calls = finish_calls(calls)?;
    if (finish_reason.as_deref() == Some("tool_calls")) == tool_calls.is_empty() {
        return Err(INVALID.into());
    }
    Ok(Message {
        content,
        tool_calls,
    })
}

fn read_line(
    reader: &mut impl BufRead,
    line: &mut Vec<u8>,
    total_bytes: &mut usize,
    skip_lf: &mut bool,
) -> Result<bool, String> {
    line.clear();
    loop {
        let chunk = match reader.fill_buf() {
            Ok(chunk) => chunk,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return Err("The provider response could not be read.".into()),
        };
        if chunk.is_empty() {
            return Ok(false);
        }
        // A CR can terminate a line immediately. Swallow its optional LF on
        // the next read, even when the pair spans network chunks.
        let skip = usize::from(std::mem::take(skip_lf) && chunk[0] == b'\n');
        let bytes = &chunk[skip..];
        let end = bytes.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
        let length = end.unwrap_or(bytes.len());
        let consumed = skip + length + usize::from(end.is_some());
        *total_bytes = total_bytes.saturating_add(consumed);
        if line.len().saturating_add(length) > MAX_FRAME_BYTES || *total_bytes > MAX_STREAM_BYTES {
            return Err("The provider response exceeded its size limit.".into());
        }
        line.extend_from_slice(&bytes[..length]);
        *skip_lf = end.is_some_and(|index| bytes[index] == b'\r');
        reader.consume(consumed);
        if end.is_some() {
            return Ok(true);
        }
    }
}

fn process_event(
    data: &[u8],
    content: &mut String,
    calls: &mut Vec<PartialToolCall>,
    finish_reason: &mut Option<String>,
    on_text: &mut impl FnMut(&str) -> Result<(), String>,
    done: &mut bool,
) -> Result<(), String> {
    let data = std::str::from_utf8(data).map_err(|_| INVALID)?;
    if data == "[DONE]" {
        if finish_reason.is_none() {
            return Err(INVALID.into());
        }
        *done = true;
        return Ok(());
    }
    let value: Value = serde_json::from_str(data).map_err(|_| INVALID)?;
    if value.get("error").is_some() {
        return Err("The provider reported a streaming error.".into());
    }
    let chunk: ResponseChunk = serde_json::from_value(value).map_err(|_| INVALID)?;
    if chunk.choices.is_empty() {
        // Usage-only events have no choices.
        return if chunk.usage.is_some() {
            Ok(())
        } else {
            Err(INVALID.into())
        };
    }
    if *done || finish_reason.is_some() {
        return Err(INVALID.into());
    }
    if chunk.choices.len() != 1 {
        return Err(INVALID.into());
    }
    let choice = chunk.choices.into_iter().next().expect("one choice");
    if choice.index != 0 {
        return Err(INVALID.into());
    }
    let delta = choice.delta.ok_or(INVALID)?;
    if delta
        .role
        .as_deref()
        .is_some_and(|role| role != "assistant")
    {
        return Err(INVALID.into());
    }
    if let Some(text) = delta.content {
        if content.len().saturating_add(text.len()) > MAX_CONTENT_BYTES {
            return Err("The provider response exceeded its text limit.".into());
        }
        content.push_str(&text);
        if !text.is_empty() {
            on_text(&text)?;
        }
    }
    if let Some(deltas) = delta.tool_calls {
        merge_calls(calls, deltas)?;
    }
    if let Some(reason) = choice.finish_reason {
        if !matches!(reason.as_str(), "stop" | "tool_calls") {
            return Err("The provider did not finish the response successfully.".into());
        }
        *finish_reason = Some(reason);
    }
    Ok(())
}

fn merge_calls(calls: &mut Vec<PartialToolCall>, deltas: Vec<ToolCallDelta>) -> Result<(), String> {
    for delta in deltas {
        if delta.index >= MAX_TOOL_CALLS {
            return Err(INVALID.into());
        }
        if calls.len() <= delta.index {
            calls.resize_with(delta.index + 1, PartialToolCall::default);
        }
        let call = &mut calls[delta.index];
        if let Some(id) = delta.id {
            if id.is_empty()
                || id.len() > MAX_TOOL_ID_BYTES
                || call.id.as_ref().is_some_and(|old| old != &id)
            {
                return Err(INVALID.into());
            }
            call.id = Some(id);
        }
        if delta.kind.as_deref().is_some_and(|kind| kind != "function") {
            return Err(INVALID.into());
        }
        if let Some(function) = delta.function {
            if let Some(name) = function.name {
                if call.name.len().saturating_add(name.len()) > MAX_TOOL_NAME_BYTES {
                    return Err(INVALID.into());
                }
                call.name.push_str(&name);
            }
            if let Some(arguments) = function.arguments {
                if call.arguments.len().saturating_add(arguments.len()) > MAX_TOOL_ARGUMENT_BYTES {
                    return Err("The provider tool arguments exceeded their size limit.".into());
                }
                call.arguments.push_str(&arguments);
            }
        }
    }
    Ok(())
}

fn finish_calls(calls: Vec<PartialToolCall>) -> Result<Vec<ToolCall>, String> {
    let mut finished = Vec::with_capacity(calls.len());
    let mut ids = std::collections::BTreeSet::new();
    let mut gap = false;
    for call in calls {
        if call.name.is_empty() && call.id.is_none() && call.arguments.is_empty() {
            gap = true;
            continue;
        }
        if gap {
            return Err(INVALID.into());
        }
        let id = call.id.ok_or(INVALID)?;
        if !ids.insert(id.clone()) || call.name.trim().is_empty() || call.arguments.is_empty() {
            return Err(INVALID.into());
        }
        let arguments: Value = serde_json::from_str(&call.arguments).map_err(|_| INVALID)?;
        let arguments = arguments.as_object().cloned().ok_or(INVALID)?;
        finished.push(ToolCall {
            id,
            name: call.name,
            arguments,
        });
    }
    Ok(finished)
}

#[cfg(test)]
#[path = "sse_tests.rs"]
mod tests;
