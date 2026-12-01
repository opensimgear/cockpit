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

pub(crate) mod readiness;
pub(crate) mod settings;
mod stream;
#[cfg(test)]
mod tests;

const DISCOVER: &str = "cockpit_tools";
const MAX_ROUNDS: usize = 8;
const MAX_ADVERTISED_TOOLS: usize = 12;
const MAX_HISTORY_BYTES: usize = 512 * 1024;
const MAX_HISTORY_TURNS: usize = 12;
const MAX_HISTORY_ITEM_BYTES: usize = 8 * 1024;
const MAX_HISTORY_INPUT_BYTES: usize = 64 * 1024;
const MAX_TOOL_RESULT_BYTES: usize = 24 * 1024;
const STOPPED: &str = "The local assistant turn stopped.";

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
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HistoryTurn {
    pub(crate) prompt: String,
    pub(crate) text: String,
}

pub(super) struct Turn {
    request: Uuid,
    run: AssistantRun,
}

impl Server {
    #[cfg(test)]
    fn begin_ollama(&self, request: Uuid) -> Result<AssistantRun, String> {
        self.begin_ollama_generation(request, 0)
    }

    fn begin_ollama_generation(
        &self,
        request: Uuid,
        revision: u64,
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
        if current.as_ref().is_some_and(|turn| turn.request == request) {
            return Err("This local assistant request was already started.".into());
        }
        let run = self.start_assistant_run(RunProvider::Embedded, revision)?;
        *current = Some(Turn {
            request,
            run: run.clone(),
        });
        Ok(run)
    }

    fn stop_ollama(&self, request: Uuid, expected_run: Option<&AssistantRun>) -> bool {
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
        self.finish_ollama(run, request, port, model, prompt, history)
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
    ) -> Result<Answer, String> {
        let mut answer = Answer::default();
        let result = self
            .run_ollama(&run, port, model, prompt, history, &mut answer)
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
            answer.text = error;
        }
        Ok(answer)
    }

    async fn run_ollama(
        self: &Arc<Self>,
        run: &AssistantRun,
        port: u16,
        model: &str,
        prompt: &str,
        history: &[HistoryTurn],
        answer: &mut Answer,
    ) -> Result<(), String> {
        let mut tools = BTreeMap::new();
        for name in ["profile_status", "profiles_list"] {
            self.offer_tool(run, &mut tools, name)?;
        }
        tools.insert(DISCOVER.into(), json!({
            "type":"function","function":{
                "name":DISCOVER,
                "description":"List Cockpit tools by name prefix, or request an exact tool name to add its definition to the next round.",
                "parameters":{"type":"object","additionalProperties":false,"properties":{
                    "prefix":{"type":"string"},"offset":{"type":"integer","minimum":0},
                    "name":{"type":"string"}
                }}
            }
        }));
        let mut messages = vec![
            json!({"role":"system","content":"You help configure OpenSimGear Cockpit. Discover tools with cockpit_tools. Generate a fresh lowercase UUID for new operations when required. Report pending approvals and uncertain receipts as such. Read native state to verify a change."}),
        ];
        for turn in history {
            messages.push(json!({"role":"user","content":turn.prompt}));
            messages.push(json!({"role":"assistant","content":turn.text}));
        }
        messages.push(json!({"role":"user","content":prompt}));
        for round in 0..MAX_ROUNDS {
            self.check_provider_run(run).map_err(|_| STOPPED)?;
            let body = json!({
                "model":model, "stream":true, "messages":messages,
                "tools":tools.values().collect::<Vec<_>>(),
            });
            if serde_json::to_vec(&body).map_or(true, |bytes| bytes.len() > MAX_HISTORY_BYTES) {
                return Err("The local assistant reached its conversation size limit.".into());
            }
            let reply = tauri::async_runtime::spawn_blocking(move || stream::exchange(port, body))
                .await
                .map_err(|_| "The local assistant worker stopped.")??;
            self.check_provider_run(run).map_err(|_| STOPPED)?;
            if reply.tool_calls.is_empty() {
                answer.text = reply.content;
                return Ok(());
            }
            messages.push(json!(&reply));
            let offered: Vec<_> = tools.keys().cloned().collect();
            for (index, call) in reply.tool_calls.into_iter().enumerate() {
                self.check_provider_run(run).map_err(|_| STOPPED)?;
                let name = call.function.name;
                let arguments = call.function.arguments;
                let result = if !offered.contains(&name) {
                    json!({"ok":false,"error":"Add the exact tool name with cockpit_tools before calling it."})
                } else if name == DISCOVER {
                    self.discover_ollama_tool(run, &mut tools, &arguments)
                } else {
                    let operation_id = arguments
                        .get("operationId")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    let reply = self
                        .call_assistant_provider(
                            run,
                            ProviderToolCall {
                                call_id: format!("ollama-{round}-{index}"),
                                name: name.clone(),
                                arguments,
                            },
                        )
                        .await;
                    if super::mcp_tools::is_mutation(&name) {
                        self.record_ollama_operation(
                            run,
                            &mut answer.operations,
                            &name,
                            operation_id,
                            &reply,
                        );
                    }
                    reply
                        .map_err(|error| match error {
                            ProviderToolError::Retired => STOPPED,
                            ProviderToolError::Capacity => {
                                "The local assistant reached its tool call limit."
                            }
                            _ => "Cockpit rejected the local assistant tool request.",
                        })?
                        .result
                };
                let mut content = result.to_string();
                if content.len() > MAX_TOOL_RESULT_BYTES {
                    content = json!({"ok":false,"operationId":result["operationId"],
                        "error":"This result is too large for the local assistant. Use a smaller inspection page or check the original operation."}).to_string();
                }
                messages.push(json!({"role":"tool","tool_name":name,"content":content}));
            }
        }
        Err("The local assistant reached its tool round limit.".into())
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

fn validate_prompt(prompt: &str) -> Result<(), String> {
    if prompt.is_empty() || prompt.len() > 8192 {
        return Err("Enter a prompt of up to 8,192 bytes.".into());
    }
    Ok(())
}

fn validate_history(history: &[HistoryTurn]) -> Result<(), String> {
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

fn require_local(window: &tauri::WebviewWindow) -> Result<(), String> {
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
pub async fn mcp_ollama_ask(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    request_id: Uuid,
    expected_revision: u64,
    prompt: String,
    history: Option<Vec<HistoryTurn>>,
) -> Result<Answer, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    let prompt = prompt.trim();
    validate_prompt(prompt)?;
    let history = history.unwrap_or_default();
    validate_history(&history)?;
    let setup = server.clone();
    let (run, settings) = tauri::async_runtime::spawn_blocking(move || {
        setup.begin_saved_ollama(request_id, expected_revision)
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
