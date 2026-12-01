//! Built-in assistant turns use ACP and the shared native tool dispatcher.
mod acp_bridge;
mod page_context;
mod permissions;
pub(crate) use page_context::PageContext;
pub(crate) use permissions::PermissionMode;
pub(super) use permissions::AUTO_DESTRUCTIVE_NOTE;
pub(crate) mod commands;
pub(super) use commands::require_local;

use super::{
    managed_acp::NativeProvider,
    provider::{ProviderToolCall, ProviderToolError, ProviderToolResult},
    Arc, AssistantRun, RunProvider, Server, Value,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use uuid::Uuid;

mod approval_state;
mod progress;
pub(crate) use progress::Progress;
pub(in crate::mcp) use progress::{ProgressLog, ProgressSink};
pub(super) const MAX_HISTORY_TURNS: usize = 12;
pub(super) const MAX_HISTORY_ITEM_BYTES: usize = 8 * 1024;
pub(super) const MAX_HISTORY_INPUT_BYTES: usize = 64 * 1024;
pub(super) const STOPPED: &str = "The local assistant turn stopped.";

#[derive(Default)]
pub(in crate::mcp) struct TurnOptions {
    permission_mode: PermissionMode,
    page_context: Option<PageContext>,
    models: super::assistant_selection::ModelSettings,
}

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
    fn begin_fixture_assistant(&self, request: Uuid) -> Result<AssistantRun, String> {
        self.begin_assistant_generation(request, 0, RunProvider::Embedded)
    }

    pub(super) fn begin_assistant_generation(
        &self,
        request: Uuid,
        revision: u64,
        provider: RunProvider,
    ) -> Result<AssistantRun, String> {
        self.begin_owned_assistant_generation(request, revision, provider, None)
    }

    pub(super) fn begin_owned_assistant_generation(
        &self,
        request: Uuid,
        revision: u64,
        provider: RunProvider,
        owner: Option<super::Principal>,
    ) -> Result<AssistantRun, String> {
        let mut current = self
            .assistant_turn
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if self
            .cancelled_assistant_requests
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&request)
        {
            return Err(STOPPED.into());
        }
        if self
            .assistant_approval_runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .any(|(id, _)| *id == request)
        {
            return Err("This local assistant request was already started.".into());
        }
        let run = match owner {
            Some(owner) => self.start_owned_assistant_run(provider, revision, Some(owner))?,
            None => self.start_assistant_run(provider, revision)?,
        };
        let mut associations = self
            .assistant_approval_runs
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if associations.len() == 32 {
            associations.pop_front();
        }
        associations.push_back((request, run.clone()));
        *current = Some(Turn {
            request,
            run: run.clone(),
        });
        Ok(run)
    }

    pub(super) fn stop_assistant(
        &self,
        request: Uuid,
        expected_run: Option<&AssistantRun>,
    ) -> bool {
        self.retire_assistant(request, expected_run, false)
    }

    fn cancel_assistant(&self, request: Uuid) -> bool {
        self.retire_assistant(request, None, true)
    }

    fn retire_assistant(
        &self,
        request: Uuid,
        expected_run: Option<&AssistantRun>,
        may_precede_ask: bool,
    ) -> bool {
        let run = {
            let mut current = self
                .assistant_turn
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if may_precede_ask {
                // Ask and Stop can reach their workers in either order. Record
                // the exact ID while holding the same lock used at admission.
                let mut cancelled = self
                    .cancelled_assistant_requests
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

    pub(in crate::mcp) async fn finish_assistant(
        self: &Arc<Self>,
        run: AssistantRun,
        request: Uuid,
        provider: NativeProvider,
        revision: u64,
        prompt: &str,
        history: &[HistoryTurn],
        sink: Option<ProgressSink>,
        options: TurnOptions,
    ) -> Result<Answer, String> {
        let progress = progress::Reporter::new(self.clone(), run.clone(), request, sink);
        let mut answer = Answer::default();
        let result = self
            .run_acp(
                &run,
                provider,
                revision,
                prompt,
                history,
                &mut answer,
                progress,
                options,
            )
            .await;
        if let Err(error) = result {
            self.stop_assistant(request, Some(&run));
            if answer.operations.is_empty() {
                return Err(error);
            }
            for operation in &mut answer.operations {
                if operation.state != "awaiting-approval" && operation.state != "pending" {
                    continue;
                }
                if let Some(phase) =
                    self.assistant_receipt_state(&run, operation.operation_id.as_deref())
                {
                    operation.state = phase;
                }
            }
            answer.text = error.clone();
            answer.error = Some(error);
        }
        Ok(answer)
    }

    fn assistant_receipt_state(&self, run: &AssistantRun, id: Option<&str>) -> Option<String> {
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

    fn record_assistant_operation(
        &self,
        run: &AssistantRun,
        operations: &mut Vec<Operation>,
        tool: &str,
        operation_id: Option<String>,
        reply: &Result<ProviderToolResult, ProviderToolError>,
    ) -> Option<String> {
        let (state, receipt_id) = match reply {
            Ok(reply) => {
                let receipt_id = reply.result["operationId"]
                    .as_str()
                    .or_else(|| reply.result["data"]["operationId"].as_str())
                    .filter(|id| {
                        Some(*id) == operation_id.as_deref()
                            && reply.result["error"]["code"] != "operation_conflict"
                            && self.assistant_receipt_state(run, Some(id)).is_some()
                    });
                (
                    operation_state(&reply.result).into(),
                    receipt_id.map(str::to_owned),
                )
            }
            // Retirement suppresses provider delivery. The native receipt can still survive it.
            Err(ProviderToolError::Retired)
                if !operations
                    .iter()
                    .any(|operation| operation.operation_id == operation_id) =>
            {
                (
                    self.assistant_receipt_state(run, operation_id.as_deref())?,
                    operation_id,
                )
            }
            Err(_) => return None,
        };
        operations.push(Operation {
            tool: tool.into(),
            operation_id: receipt_id.clone(),
            state,
        });
        receipt_id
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

#[cfg(test)]
#[path = "runner_tests.rs"]
mod runner_tests;
