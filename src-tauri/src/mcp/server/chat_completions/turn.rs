use super::{completion_url, sse};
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
        if api_key.is_empty()
            || api_key.len() > 4096
            || !api_key.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err("Enter an API key without spaces or control characters.".into());
        }
        Ok(Self {
            endpoint: completion_url(endpoint)?,
            api_key,
        })
    }

    pub(in crate::mcp) fn exchange(
        &self,
        body: Value,
        mut observer: impl FnMut(&str, bool) -> Result<(), String>,
    ) -> Result<sse::Message, String> {
        let response = chat(
            &self.endpoint,
            &self.api_key,
            body,
            Duration::from_secs(180),
        )?;
        let mut content = String::new();
        let reply = sse::read_stream(BufReader::new(response.into_reader()), |text| {
            content.push_str(text);
            observer(&content, false)
        })?;
        observer(&reply.content, true)?;
        Ok(reply)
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
        .map_err(|error| match error {
            ureq::Error::Status(401 | 403, _) => {
                "The endpoint rejected the API key or model access."
            }
            ureq::Error::Status(429, _) => {
                "The endpoint reported a rate or usage limit. Try again later."
            }
            _ => "Could not reach the Chat Completions endpoint. Check the URL and model.",
        })?;
    if response.status() != 200 {
        return Err("The endpoint did not accept the Chat Completions request.".into());
    }
    let media = response.header("Content-Type").unwrap_or_default();
    if !media
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
    {
        return Err("The endpoint did not return a streaming Chat Completions response.".into());
    }
    Ok(response)
}
