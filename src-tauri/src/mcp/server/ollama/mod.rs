//! Local Ollama turns using the shared native tool dispatcher.
use super::{
    provider::{ProviderToolCall, ProviderToolError, ProviderToolResult},
    Arc, AssistantRun, RunProvider, Server, Value,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map};
use std::collections::BTreeMap;
use tauri::Manager;
use uuid::Uuid;

mod progress;
mod approval_state;
pub(crate) mod readiness;
pub(crate) mod settings;
mod stream;
mod turn;
pub(in crate::mcp) use turn::Transport;
pub(crate) use progress::Progress;
pub(in crate::mcp) use progress::{ProgressLog, ProgressSink};
#[cfg(test)]
mod tests;

const DISCOVER: &str = "cockpit_tools";
const MAX_ROUNDS: usize = 8;
const MAX_ADVERTISED_TOOLS: usize = 12;
const MAX_HISTORY_BYTES: usize = 512 * 1024;
pub(super) const MAX_HISTORY_TURNS: usize = 12;
pub(super) const MAX_HISTORY_ITEM_BYTES: usize = 8 * 1024;
pub(super) const MAX_HISTORY_INPUT_BYTES: usize = 64 * 1024;
const MAX_TOOL_RESULT_BYTES: usize = 24 * 1024;
pub(super) const STOPPED: &str = "The local assistant turn stopped.";

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Operation {
    tool: String,
    operation_id: Option<String>,
    state: String,
}

#[derive(Default, Serialize)]
pub(crate) struct Answer {
    text: String,
    operations: Vec<Operation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HistoryTurn {
    pub(crate) prompt: String,
    pub(crate) text: String,
}

pub(super) struct Turn {
    request: Uuid,
    pub(super) run: AssistantRun,
}

impl Server {
    #[cfg(test)]
    fn begin_ollama(&self, request: Uuid) -> Result<AssistantRun, String> {
        self.begin_ollama_generation(request, 0, RunProvider::Embedded)
    }

    pub(super) fn begin_ollama_generation(
        &self,
        request: Uuid,
        revision: u64,
        provider: RunProvider,
    ) -> Result<AssistantRun, String> {
        self.begin_owned_ollama_generation(request, revision, provider, None)
    }

    pub(super) fn begin_owned_ollama_generation(
        &self,
        request: Uuid,
        revision: u64,
        provider: RunProvider,
        owner: Option<super::Principal>,
    ) -> Result<AssistantRun, String> {
        let mut current = self.ollama.lock().unwrap_or_else(|p| p.into_inner());
        if self
            .cancelled_ollama_requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&request)
        {
            return Err(STOPPED.into());
        }
        if self.ollama_approval_runs.lock().unwrap_or_else(|p| p.into_inner())
            .iter().any(|(id, _)| *id == request) {
            return Err("This local assistant request was already started.".into());
        }
        let run = match owner {
            Some(owner) => self.start_owned_assistant_run(provider, revision, Some(owner))?,
            None => self.start_assistant_run(provider, revision)?,
        };
        let mut associations = self.ollama_approval_runs.lock().unwrap_or_else(|p| p.into_inner());
        if associations.len() == 32 { associations.pop_front(); }
        associations.push_back((request, run.clone()));
        *current = Some(Turn {
            request,
            run: run.clone(),
        });
        Ok(run)
    }

    pub(super) fn stop_ollama(&self, request: Uuid, expected_run: Option<&AssistantRun>) -> bool {
        self.retire_ollama(request, expected_run, false)
    }

    fn cancel_ollama(&self, request: Uuid) -> bool {
        self.retire_ollama(request, None, true)
    }

    fn retire_ollama(
        &self,
        request: Uuid,
        expected_run: Option<&AssistantRun>,
        may_precede_ask: bool,
    ) -> bool {
        let run = {
            let mut current = self.ollama.lock().unwrap_or_else(|p| p.into_inner());
            if may_precede_ask {
                // Ask and Stop can reach their workers in either order. Record
                // the exact ID while holding the same lock used at admission.
                let mut cancelled = self
                    .cancelled_ollama_requests
                    .lock()
                    .unwrap_or_else(|p| p.into_inner());
                if !cancelled.contains(&request) {
                    if cancelled.len() == 64 {
                        cancelled.pop_front();
                    }
                    cancelled.push_back(request);
                }
            }
            if !current.as_ref().is_some_and(|turn| {
                turn.request == request && expected_run.is_none_or(|run| run == &turn.run)
            }) {
                return may_precede_ask;
            }
            current.take().expect("checked local assistant turn").run
        };
        self.retire_assistant_run(&run);
        true
    }

    #[cfg(test)]
    async fn ask_ollama(
        self: &Arc<Self>,
        request: Uuid,
        port: u16,
        model: &str,
        prompt: &str,
    ) -> Result<Answer, String> {
        self.ask_ollama_with_history(request, port, model, prompt, &[])
            .await
    }

    #[cfg(test)]
    async fn ask_ollama_with_history(
        self: &Arc<Self>,
        request: Uuid,
        port: u16,
        model: &str,
        prompt: &str,
        history: &[HistoryTurn],
    ) -> Result<Answer, String> {
        let model = model.trim();
        let prompt = prompt.trim();
        if port < 1024 || !valid_model(model) {
            return Err("Choose a local Ollama port and model name.".into());
        }
        validate_prompt(prompt)?;
        validate_history(history)?;
        let run = self.begin_ollama(request)?;
        self.finish_ollama(run, request, port, model, prompt, history, None)
            .await
    }

    async fn finish_ollama(
        self: &Arc<Self>,
        run: AssistantRun,
        request: Uuid,
        port: u16,
        model: &str,
        prompt: &str,
        history: &[HistoryTurn],
        channel: Option<tauri::ipc::Channel<Progress>>,
    ) -> Result<Answer, String> {
        self.finish_assistant(
            run, request, Transport::Ollama(port), model, prompt, history,
            channel.map(ProgressSink::Desktop),
        )
            .await
    }

    pub(in crate::mcp) async fn finish_assistant(
        self: &Arc<Self>,
        run: AssistantRun,
        request: Uuid,
        transport: Transport,
        model: &str,
        prompt: &str,
        history: &[HistoryTurn],
        sink: Option<ProgressSink>,
    ) -> Result<Answer, String> {
        let progress = progress::Reporter::new(self.clone(), run.clone(), request, sink);
        let mut answer = Answer::default();
        let result = self
            .run_assistant(&run, transport, model, prompt, history, &mut answer, progress)
            .await;
        if let Err(error) = result {
            self.stop_ollama(request, Some(&run));
            if answer.operations.is_empty() {
                return Err(error);
            }
            for operation in &mut answer.operations {
                if operation.state != "awaiting-approval" && operation.state != "pending" {
                    continue;
                }
                if let Some(phase) =
                    self.ollama_receipt_state(&run, operation.operation_id.as_deref())
                {
                    operation.state = phase;
                }
            }
            answer.text = error.clone();
            answer.error = Some(error);
        }
        Ok(answer)
    }

    fn ollama_receipt_state(&self, run: &AssistantRun, id: Option<&str>) -> Option<String> {
        let text = id?;
        let id = Uuid::parse_str(text).ok()?;
        if id.to_string() != text {
            return None;
        }
        let receipt = self.assistant_operation_receipt(run, id)?;
        match serde_json::to_value(receipt.phase).ok()? {
            Value::String(phase) => Some(phase),
            _ => None,
        }
    }

    pub(super) fn reconcile_owned_turn(&self, run: &AssistantRun, answer: &mut Value) {
        if let Some(operations) = answer["operations"].as_array_mut() {
            for operation in operations {
                if matches!(operation["state"].as_str(), Some("pending" | "awaiting-approval" | "executing")) {
                    if let Some(phase) = self.ollama_receipt_state(run, operation["operationId"].as_str()) {
                        operation["state"] = json!(phase);
                    }
                }
            }
        }
    }

    fn record_ollama_operation(
        &self,
        run: &AssistantRun,
        operations: &mut Vec<Operation>,
        tool: &str,
        operation_id: Option<String>,
        reply: &Result<ProviderToolResult, ProviderToolError>,
    ) {
        let state = match reply {
            Ok(reply) => Some(operation_state(&reply.result).into()),
            // Retirement suppresses provider delivery. The native receipt can still survive it.
            Err(ProviderToolError::Retired)
                if !operations
                    .iter()
                    .any(|operation| operation.operation_id == operation_id) =>
            {
                self.ollama_receipt_state(run, operation_id.as_deref())
            }
            Err(_) => None,
        };
        if let Some(state) = state {
            operations.push(Operation {
                tool: tool.into(),
                operation_id,
                state,
            });
        }
    }

    fn offer_tool(
        &self,
        run: &AssistantRun,
        tools: &mut BTreeMap<String, Value>,
        name: &str,
    ) -> Result<(), String> {
        if !tools.contains_key(name) && tools.len() >= MAX_ADVERTISED_TOOLS {
            return Err("The local assistant reached its selected tool limit.".into());
        }
        let definition = self
            .assistant_tool_definition(run, name)
            .map_err(|_| "This Cockpit tool is unavailable.")?;
        tools.insert(name.into(), json!({"type":"function","function":{
            "name":name,"description":definition["description"],"parameters":definition["inputSchema"]
        }}));
        Ok(())
    }

    fn discover_ollama_tool(
        &self,
        run: &AssistantRun,
        tools: &mut BTreeMap<String, Value>,
        arguments: &Map<String, Value>,
    ) -> Value {
        if let Some(name) = arguments.get("name").and_then(Value::as_str) {
            return match self.offer_tool(run, tools, name) {
                Ok(()) => json!({"ok":true,"availableNextRound":name}),
                Err(error) => json!({"ok":false,"error":error}),
            };
        }
        let prefix = arguments
            .get("prefix")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let offset = arguments.get("offset").and_then(Value::as_u64).unwrap_or(0);
        match usize::try_from(offset)
            .ok()
            .and_then(|offset| self.assistant_tool_catalogue(run, prefix, offset).ok())
        {
            Some(page) => json!({"ok":true,"catalogue":page}),
            None => json!({"ok":false,"error":"Choose a valid tool prefix and page offset."}),
        }
    }
}

fn operation_state(result: &Value) -> &str {
    if result["ok"] == true {
        return result["data"]["state"].as_str().unwrap_or("completed");
    }
    match result["error"]["code"].as_str() {
        Some("outcome_pending") => "pending",
        Some("outcome_uncertain" | "native_failure" | "response_limit") => "uncertain",
        _ => "failed",
    }
}

fn valid_model(model: &str) -> bool {
    !model.is_empty() && model.len() <= 128 && !model.chars().any(char::is_control)
}

pub(super) fn validate_prompt(prompt: &str) -> Result<(), String> {
    if prompt.is_empty() || prompt.len() > 8192 {
        return Err("Enter a prompt of up to 8,192 bytes.".into());
    }
    Ok(())
}

pub(super) fn bounded_text(text: &str, limit: usize) -> &str {
    let mut end = text.len().min(limit);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

pub(super) fn validate_history(history: &[HistoryTurn]) -> Result<(), String> {
    if history.len() > MAX_HISTORY_TURNS {
        return Err("The local assistant accepts up to 12 prior turns.".into());
    }
    let mut total = 0usize;
    for turn in history {
        for text in [&turn.prompt, &turn.text] {
            if text.trim().is_empty() || text.len() > MAX_HISTORY_ITEM_BYTES {
                return Err(
                    "Each prior local assistant message must contain 1 to 8,192 bytes of text."
                        .into(),
                );
            }
            total = total
                .checked_add(text.len())
                .ok_or_else(|| "The local assistant history is too large.".to_owned())?;
        }
    }
    if total > MAX_HISTORY_INPUT_BYTES {
        return Err("The local assistant history exceeds 65,536 bytes.".into());
    }
    Ok(())
}

pub(super) fn require_local(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main"
        && window.url().ok().is_some_and(|url| {
            crate::local_document(&url, window.app_handle().config().build.dev_url.as_ref())
        })
    {
        Ok(())
    } else {
        Err("Local assistant controls require the Cockpit window.".into())
    }
}

#[tauri::command]
pub async fn mcp_ollama_approval_state(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    request_ids: Vec<Uuid>,
    operations: Vec<approval_state::TrackedOperation>,
) -> Result<approval_state::ApprovalState, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.ollama_approval_state(&request_ids, &operations))
        .await.map_err(|_| "Cockpit could not read local assistant approvals.".to_owned())?
}

#[tauri::command]
pub async fn mcp_ollama_ask(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    request_id: Uuid,
    expected_revision: u64,
    prompt: String,
    history: Option<Vec<HistoryTurn>>,
    progress: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<Answer, String> {
    require_local(&window)?;
    let progress = progress.map(|id| id.channel_on(window.as_ref().clone()));
    let server = state.inner().clone();
    let prompt = prompt.trim();
    validate_prompt(prompt)?;
    let history = history.unwrap_or_default();
    validate_history(&history)?;
    let setup = server.clone();
    let (run, settings) = tauri::async_runtime::spawn_blocking(move || {
        setup.begin_implicit_ollama(request_id, expected_revision)
    })
    .await
    .map_err(|_| "The Ollama settings worker stopped.")??;
    server
        .finish_ollama(
            run,
            request_id,
            settings.port,
            &settings.model,
            prompt,
            &history,
            progress,
        )
        .await
}

#[tauri::command]
pub async fn mcp_ollama_stop(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    request_id: Uuid,
) -> Result<bool, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.cancel_ollama(request_id))
        .await
        .map_err(|_| "Cockpit could not stop the local assistant.".into())
}
