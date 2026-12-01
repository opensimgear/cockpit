//! Native capability check for OpenAI-compatible Chat Completions endpoints.
use serde::Serialize;
use serde_json::json;
use std::{io::BufReader, net::IpAddr, time::Duration};
use tauri::Url;
use tokio::sync::Semaphore;

mod sse;
pub(crate) mod settings;

const CHECK_TOOL: &str = "cockpit_connection_check";
const INVALID_URL: &str = "Use an HTTPS endpoint or HTTP with a literal loopback IP. Remove any credentials, query, or fragment from the URL.";
static PROBE_SLOT: Semaphore = Semaphore::const_new(1);

#[derive(Serialize)]
pub(crate) struct Probe {
    model: String,
    streaming: bool,
    tools: bool,
}

fn completion_url(endpoint: &str) -> Result<Url, String> {
    let endpoint = endpoint.trim();
    if endpoint.len() > 2048
        || endpoint
            .chars()
            .any(|ch| ch.is_whitespace() || ch.is_control())
        || endpoint.contains(['\\', '?', '#'])
    {
        return Err(INVALID_URL.into());
    }
    let (_, address) = endpoint.split_once("://").ok_or(INVALID_URL)?;
    let authority = address.split('/').next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(INVALID_URL.into());
    }
    let mut url = Url::parse(endpoint).map_err(|_| INVALID_URL)?;
    let host = url.host_str().ok_or(INVALID_URL)?;
    let loopback = host
        .trim_matches(['[', ']'])
        .parse::<IpAddr>()
        .is_ok_and(|ip| ip.is_loopback());
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback) {
        return Err(INVALID_URL.into());
    }
    url.path_segments_mut()
        .map_err(|_| INVALID_URL)?
        .pop_if_empty()
        .extend(["chat", "completions"]);
    Ok(url)
}

fn probe(endpoint: &str, model: &str, api_key: &str) -> Result<Probe, String> {
    let url = completion_url(endpoint)?;
    let model = model.trim();
    if model.is_empty() || model.len() > 128 || model.chars().any(char::is_control) {
        return Err("Enter a model name of up to 128 bytes.".into());
    }
    if api_key.is_empty()
        || api_key.len() > 4096
        || !api_key.bytes().all(|byte| byte.is_ascii_graphic())
    {
        return Err("Enter an API key without spaces or control characters.".into());
    }
    let response = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(15))
        .timeout_write(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .build()
        .post(url.as_str())
        .set("Accept", "text/event-stream")
        .set("Authorization", &format!("Bearer {api_key}"))
        .send_json(json!({
            "model": model,
            "stream": true,
            "max_completion_tokens": 512,
            "messages": [{"role":"user","content":"Call cockpit_connection_check with no arguments. This is a connection test."}],
            "tools": [{"type":"function","function":{
                "name":CHECK_TOOL,"description":"Verify streamed function calls.",
                "parameters":{"type":"object","properties":{},"additionalProperties":false}
            }}],
            "tool_choice": {"type":"function","function":{"name":CHECK_TOOL}}
        }))
        .map_err(|err| match err {
            ureq::Error::Status(401 | 403, _) => "The endpoint rejected the API key or model access.",
            ureq::Error::Status(429, _) => "The endpoint reported a rate or usage limit. Try again later.",
            _ => "Could not reach the Chat Completions endpoint. Check the URL and model.",
        })?;
    if response.status() != 200 {
        return Err("The endpoint did not accept the Chat Completions request.".into());
    }
    let content_type = response.header("Content-Type").unwrap_or_default();
    if !content_type
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
    {
        return Err("The endpoint did not return a streaming Chat Completions response.".into());
    }
    let reply = sse::read_stream(BufReader::new(response.into_reader()), |_| Ok(()))?;
    if !matches!(reply.tool_calls.as_slice(), [call] if call.name == CHECK_TOOL && call.arguments.is_empty())
    {
        return Err("The model did not return the expected streaming tool call.".into());
    }
    Ok(Probe {
        model: model.into(),
        streaming: true,
        tools: true,
    })
}

#[tauri::command]
pub async fn mcp_chat_completions_probe(
    window: tauri::WebviewWindow,
    endpoint: String,
    model: String,
    api_key: String,
) -> Result<Probe, String> {
    super::ollama::require_local(&window)?;
    let permit = PROBE_SLOT
        .try_acquire()
        .map_err(|_| "An API connection test is already running.")?;
    tauri::async_runtime::spawn_blocking(move || {
        let _permit = permit;
        probe(&endpoint, &model, &api_key)
    })
    .await
    .map_err(|_| "The API connection test worker stopped.")?
}

#[cfg(test)]
mod probe_tests;
