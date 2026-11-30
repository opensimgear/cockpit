use super::{require_local, stream, valid_model, Arc, Server};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::Read,
    time::{Duration, Instant},
};

const MAX_MODEL_LIST_BYTES: usize = 512 * 1024;
const MAX_MODELS: usize = 256;
const CHECK_TOOL: &str = "cockpit_connection_check";
const PROBE_VALIDITY: Duration = Duration::from_secs(600);

pub(in crate::mcp) struct Verified {
    pub(super) port: u16,
    pub(super) model: String,
    pub(super) verified_at: Instant,
}

#[derive(Debug, Serialize)]
pub(crate) struct ModelList {
    models: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ModelProbe {
    model: String,
    streaming: bool,
    tools: bool,
}

#[derive(Deserialize)]
struct Models {
    models: Vec<Model>,
}

#[derive(Deserialize)]
struct Model {
    name: String,
}

impl Server {
    pub(crate) fn ollama_models(&self, port: u16) -> Result<ModelList, String> {
        validate_port(port)?;
        let _check = self
            .ollama_readiness
            .try_lock()
            .map_err(|_| "An Ollama connection check is already running.")?;
        let response = stream::http_agent(Duration::from_secs(8))
            .get(&format!("http://127.0.0.1:{port}/api/tags"))
            .call()
            .map_err(|_| "Could not read models from Ollama on this port.")?;
        if response.status() != 200 {
            return Err("Could not read models from Ollama on this port.".into());
        }
        decode_models(response.into_reader())
    }

    pub(crate) fn ollama_probe(&self, port: u16, model: &str) -> Result<ModelProbe, String> {
        validate_port(port)?;
        let model = model.trim();
        if !valid_model(model) {
            return Err("Choose an Ollama model name.".into());
        }
        let mut check = self
            .ollama_readiness
            .try_lock()
            .map_err(|_| "An Ollama connection check is already running.")?;
        *check = None;
        let reply = stream::probe_exchange(
            port,
            json!({
                "model": model,
                "messages": [
                    {"role":"system","content":"Call the supplied function with no arguments. This is a connection test."},
                    {"role":"user","content":"Call cockpit_connection_check now."}
                ],
                "tools": [{"type":"function","function":{
                    "name":CHECK_TOOL,"description":"Return the result of a synthetic connection test.",
                    "parameters":{"type":"object","properties":{},"additionalProperties":false}
                }}],
                "options": {"temperature":0,"num_predict":128}
            }),
        )?;
        match reply.tool_calls.as_slice() {
            [call] if call.function.name == CHECK_TOOL && call.function.arguments.is_empty() => {
                *check = Some(Verified { port, model: model.into(), verified_at: Instant::now() });
                Ok(ModelProbe { model: model.into(), streaming: true, tools: true })
            }
            _ => Err("The model did not return the expected streaming tool call. Choose a tool-capable Ollama model and run the test again.".into())
        }
    }

    pub(super) fn require_ollama_probe(&self, port: u16, model: &str) -> Result<(), String> {
        let check = self
            .ollama_readiness
            .try_lock()
            .map_err(|_| "Wait for the Ollama connection check to finish.")?;
        if check.as_ref().is_some_and(|proof| {
            proof.port == port
                && proof.model == model
                && proof.verified_at.elapsed() <= PROBE_VALIDITY
        }) {
            Ok(())
        } else {
            Err("Test this Ollama model and port before saving.".into())
        }
    }
}

fn validate_port(port: u16) -> Result<(), String> {
    if port < 1024 {
        Err("Choose an Ollama port from 1024 to 65535.".into())
    } else {
        Ok(())
    }
}

fn decode_models(reader: impl Read) -> Result<ModelList, String> {
    let mut body = Vec::new();
    reader
        .take((MAX_MODEL_LIST_BYTES + 1) as u64)
        .read_to_end(&mut body)
        .map_err(|_| "The Ollama model list could not be read.")?;
    if body.len() > MAX_MODEL_LIST_BYTES {
        return Err("The Ollama model list exceeded its size limit.".into());
    }
    let list: Models =
        serde_json::from_slice(&body).map_err(|_| "Ollama returned an invalid model list.")?;
    if list.models.len() > MAX_MODELS
        || list
            .models
            .iter()
            .any(|model| !valid_model(&model.name) || model.name.trim() != model.name)
    {
        return Err("Ollama returned an invalid model list.".into());
    }
    let mut models: Vec<_> = list.models.into_iter().map(|model| model.name).collect();
    models.sort_unstable();
    models.dedup();
    Ok(ModelList { models })
}

#[tauri::command]
pub async fn mcp_ollama_models(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    port: u16,
) -> Result<ModelList, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.ollama_models(port))
        .await
        .map_err(|_| "The Ollama model list worker stopped.")?
}

#[tauri::command]
pub async fn mcp_ollama_probe(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    port: u16,
    model: String,
) -> Result<ModelProbe, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.ollama_probe(port, &model))
        .await
        .map_err(|_| "The Ollama model test worker stopped.")?
}

#[cfg(test)]
#[path = "readiness_tests.rs"]
mod tests;
