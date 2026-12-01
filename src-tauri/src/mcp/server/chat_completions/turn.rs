use super::{completion_url, sse, valid_provider_key};
use crate::mcp::provider_http;
use serde_json::Value;
use std::{io::BufReader, time::Duration};
use tauri::Url;
use zeroize::Zeroizing;

pub(in crate::mcp) struct Connection {
    endpoint: Url,
    api_key: Zeroizing<String>,
}

impl Connection {
    pub(in crate::mcp) fn new(endpoint: &str, api_key: String) -> Result<Self, String> {
        let api_key = Zeroizing::new(api_key);
        if !valid_provider_key(&api_key) {
            return Err("Enter an API key without spaces or control characters.".into());
        }
        Ok(Self {
            endpoint: completion_url(endpoint)?,
            api_key,
        })
    }

    pub(in crate::mcp) async fn open(&self, body: Value) -> Result<reqwest::Response, String> {
        let response = provider_http::client(Duration::from_secs(15))?
            .post(self.endpoint.clone())
            .header("Accept", "text/event-stream")
            .bearer_auth(self.api_key.as_str())
            .json(&body)
            .send()
            .await
            .map_err(|_| status_error(0))?;
        let status = response.status().as_u16();
        if status != 200 {
            return Err(status_error(status).into());
        }
        let media = response
            .headers()
            .get("Content-Type")
            .and_then(|value| value.to_str().ok());
        check_media_type(media)?;
        Ok(response)
    }
}

pub(in crate::mcp) fn read_exchange(
    reader: impl std::io::Read,
    mut observer: impl FnMut(&str, bool) -> Result<(), String>,
) -> Result<sse::Message, String> {
    let mut content = String::new();
    let reply = sse::read_stream(BufReader::new(reader), |text| {
        content.push_str(text);
        observer(&content, false)
    })?;
    observer(&reply.content, true)?;
    Ok(reply)
}

fn status_error(status: u16) -> &'static str {
    match status {
        401 | 403 => "The endpoint rejected the API key or model access.",
        429 => "The endpoint reported a rate or usage limit. Try again later.",
        201..=399 => "The endpoint did not accept the Chat Completions request.",
        _ => "Could not reach the Chat Completions endpoint. Check the URL and model.",
    }
}

pub(super) fn chat(
    endpoint: &Url,
    api_key: &str,
    body: Value,
    timeout: Duration,
) -> Result<ureq::Response, String> {
    let response = ureq::AgentBuilder::new()
        .try_proxy_from_env(false)
        .redirects(0)
        .timeout_connect(Duration::from_secs(5))
        .timeout_read(Duration::from_secs(15))
        .timeout_write(Duration::from_secs(10))
        .timeout(timeout)
        .build()
        .post(endpoint.as_str())
        .set("Accept", "text/event-stream")
        .set("Authorization", &format!("Bearer {api_key}"))
        .send_json(body)
        .map_err(|error| {
            status_error(match error {
                ureq::Error::Status(status, _) => status,
                _ => 0,
            })
        })?;
    if response.status() != 200 {
        return Err(status_error(response.status()).into());
    }
    check_media_type(response.header("Content-Type"))?;
    Ok(response)
}

fn check_media_type(media: Option<&str>) -> Result<(), String> {
    if !media
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
    {
        return Err("The endpoint did not return a streaming Chat Completions response.".into());
    }
    Ok(())
}
