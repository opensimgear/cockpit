//! MCP turn state belongs to the exact authenticated client incarnation.
use super::{mcp_tools, ollama, Arc, AssistantRun, Caller, Principal, Server, Value};
use serde_json::json;
use std::{collections::VecDeque, sync::Mutex};
use uuid::Uuid;

mod conversation;
use conversation::Conversation;

const RETAINED_TURNS: usize = 32;

#[derive(Default)]
pub(super) struct Turns(VecDeque<Turn>);

struct Turn {
    request: Uuid,
    signature: String,
    run: AssistantRun,
    conversation: Conversation,
    prompt: Option<String>,
    progress: Arc<Mutex<ollama::ProgressLog>>,
    stopping: bool,
    outcome: Option<Result<Value, String>>,
}

impl Turn {
    fn state(&self) -> &'static str {
        match (&self.outcome, self.stopping || self.run.is_retired()) {
            (None, false) => "running",
            (None, true) => "cancelling",
            (Some(_), true) if self.stopping => "cancelled",
            (Some(Ok(answer)), _) if answer["error"] == ollama::STOPPED => "cancelled",
            (Some(Ok(answer)), _) if answer["error"].is_string() => "failed",
            (Some(Ok(_)), _) => "completed",
            (Some(Err(error)), _) if error == ollama::STOPPED => "cancelled",
            (Some(Err(_)), _) => "failed",
        }
    }

    fn completed_text(&self) -> Option<&str> {
        let answer = self.outcome.as_ref()?.as_ref().ok()?;
        let text = ollama::bounded_text(answer["text"].as_str()?, ollama::MAX_HISTORY_ITEM_BYTES);
        (self.state() == "completed" && !text.trim().is_empty()).then_some(text)
    }

    fn clear_context(&mut self) {
        self.prompt = None;
        self.progress = Default::default();
        self.redact_answer();
    }

    fn redact_answer(&mut self) {
        if let Some(Ok(Value::Object(answer))) = self.outcome.as_mut() {
            answer.remove("text");
            answer.remove("truncated");
        }
    }

    fn snapshot(&self, server: &Server) -> Value {
        let state = self.state();
        let mut data = json!({"requestId":self.request,"state":state,"conversationId":self.conversation.id});
        if self.prompt.is_none() {
            data["conversationCleared"] = json!(true);
        }
        match &self.outcome {
            Some(Ok(answer)) => {
                let mut answer = answer.clone();
                if self.prompt.is_none() {
                    if let Some(fields) = answer.as_object_mut() {
                        fields.remove("error");
                    }
                }
                server.reconcile_owned_turn(&self.run, &mut answer);
                data["answer"] = answer;
            }
            Some(Err(error)) if state == "failed" && self.prompt.is_some() => data["error"] = json!(error),
            _ => {}
        }
        json!({"ok":true,"data":data})
    }
}

fn request_id(args: &Value, key: &str) -> Option<Uuid> {
    let raw = args[key].as_str()?;
    Uuid::parse_str(raw).ok().filter(|id| id.to_string() == raw)
}

fn unknown() -> Value {
    mcp_tools::failure(
        "operation_unknown",
        "No retained turn belongs to this caller with that ID.",
        false,
    )
}

fn unknown_conversation() -> Value {
    mcp_tools::failure(
        "conversation_unknown",
        "No retained conversation matches this caller, ID, and provider revisions.",
        false,
    )
}

pub(super) fn handles(name: &str) -> bool {
    matches!(
        name,
        "assistant_turn_start" | "assistant_turn_status" | "assistant_turn_stop"
            | "assistant_conversation_get" | "assistant_conversation_clear"
    )
}

impl Server {
    pub(super) fn external_turn_tool(
        self: &Arc<Self>,
        caller: Caller,
        name: &str,
        args: Value,
    ) -> Value {
        if let Err(error) = mcp_tools::Tools::validate_turn_call(name, &args, &caller.client_key())
        {
            return error;
        }
        let Caller::Http(owner) = caller else {
            return mcp_tools::failure(
                "access_denied",
                "Only an authenticated MCP client may manage its turns and conversations.",
                false,
            );
        };
        if name == "assistant_turn_start" {
            return self.start_external_turn(owner, args);
        }
        if matches!(name, "assistant_conversation_get" | "assistant_conversation_clear") {
            return self.external_conversation_tool(&owner, name, &args);
        }
        let Some(request) = request_id(&args, "requestId") else {
            return mcp_tools::failure(
                "invalid_arguments",
                "Use a canonical lowercase UUID for requestId.",
                false,
            );
        };
        let mut turns = self
            .external_turns
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(turn) = turns
            .0
            .iter_mut()
            .find(|turn| turn.request == request && turn.run.owner() == Some(&owner))
        else {
            return unknown();
        };
        if name == "assistant_turn_stop" {
            if turn.outcome.is_none() {
                turn.stopping = true;
            }
            self.stop_ollama(request, Some(&turn.run));
            return turn.snapshot(self);
        }
        let after = usize::try_from(args["afterSequence"].as_u64().unwrap_or(0))
            .unwrap_or(usize::MAX);
        let progress = turn
            .progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .page(after);
        let mut snapshot = turn.snapshot(self);
        snapshot["data"]["progress"] = progress;
        snapshot
    }

    fn start_external_turn(self: &Arc<Self>, owner: Principal, args: Value) -> Value {
        let Some((request, prompt)) = request_id(&args, "operationId").zip(args["prompt"].as_str()) else {
            return mcp_tools::failure(
                "invalid_arguments",
                "Provide the exact revisions, prompt, and canonical operationId.",
                false,
            );
        };
        let prompt = prompt.trim();
        if let Err(error) = ollama::validate_prompt(prompt) {
            return mcp_tools::failure("invalid_arguments", &error, false);
        }
        let continuation = args.get("conversationId").is_some();
        let id = if continuation { request_id(&args, "conversationId") } else { Some(request) };
        let Some(conversation) = id.and_then(|id| Conversation::from_args(id, &args)) else {
            return mcp_tools::failure("invalid_arguments", "Provide a canonical conversationId and the exact revisions.", false);
        };
        let signature = crate::mcp_credentials::digest(&args.to_string());
        let mut turns = self
            .external_turns
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(turn) = turns.0.iter().find(|turn| turn.request == request) {
            if turn.run.owner() != Some(&owner) {
                return unknown();
            }
            if turn.signature != signature {
                return mcp_tools::failure(
                    "operation_conflict",
                    "This operationId already identifies different work.",
                    false,
                );
            }
            if turn.prompt.is_none() {
                return unknown_conversation();
            }
            return turn.snapshot(self);
        }
        if turns.0.len() == RETAINED_TURNS && turns.0.iter().all(|turn| turn.outcome.is_none()) {
            return mcp_tools::failure("busy", "Assistant turns are still settling.", true);
        }
        let history = if continuation {
            let Some(history) = conversation.history(&turns, &owner) else {
                return unknown_conversation();
            };
            history
        } else {
            if turns.0.iter().any(|turn| turn.conversation.id == conversation.id) {
                return unknown_conversation();
            }
            Vec::new()
        };
        let (run, transport, model) =
            match self.begin_selected_assistant(request, conversation.selection, conversation.connection, Some(owner)) {
                Ok(binding) => binding,
                Err(error) => return mcp_tools::failure("turn_unavailable", &error, false),
            };
        if turns.0.len() == RETAINED_TURNS {
            let oldest = turns
                .0
                .iter()
                .position(|turn| turn.outcome.is_some())
                .expect("settled turn");
            turns.0.remove(oldest);
        }
        let progress = Arc::new(Mutex::new(ollama::ProgressLog::default()));
        turns.0.push_back(Turn {
            request,
            signature,
            run: run.clone(),
            conversation,
            prompt: Some(prompt.into()),
            progress: progress.clone(),
            stopping: false,
            outcome: None,
        });
        drop(turns);

        let server = self.clone();
        let prompt = prompt.to_owned();
        tauri::async_runtime::spawn(async move {
            let result = server
                .finish_assistant(
                    run.clone(), request, transport, &model, &prompt, &history,
                    Some(ollama::ProgressSink::Mcp(progress)),
                )
                .await
                .and_then(|answer| {
                    serde_json::to_value(answer)
                        .map_err(|_| "Cockpit could not encode the turn result.".into())
                })
                .map(|mut answer| {
                    if let Some(text) = answer["text"].as_str().filter(|text| text.len() > 32768) {
                        answer["text"] = json!(ollama::bounded_text(text, 32768));
                        answer["truncated"] = json!(true);
                    }
                    answer
                });
            let mut turns = server
                .external_turns
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if let Some(turn) = turns
                .0
                .iter_mut()
                .find(|turn| turn.request == request && turn.run == run)
            {
                turn.outcome = Some(result);
                if turn.prompt.is_none() {
                    turn.redact_answer();
                }
            }
        });
        json!({"ok":true,"data":{"requestId":request,"state":"running","conversationId":conversation.id}})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gateways::GatewayManager, mcp::RunProvider};

    #[test]
    fn terminal_status_preserves_partial_receipts_and_distinguishes_failure() {
        let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
        let run = server
            .start_assistant_run(RunProvider::Embedded, 1)
            .unwrap();
        let mut turn = Turn {
            request: Uuid::new_v4(),
            signature: String::new(),
            run,
            conversation: Conversation { id: Uuid::new_v4(), selection: 0, connection: 1 },
            prompt: Some("prompt".into()),
            progress: Default::default(),
            stopping: false,
            outcome: Some(Ok(json!({"text":"answer","operations":[]}))),
        };
        assert_eq!(turn.snapshot(&server)["data"]["state"], "completed");
        turn.outcome = Some(Ok(
            json!({"error":"Provider failed.","operations":[{"state":"completed"}]}),
        ));
        assert_eq!(turn.snapshot(&server)["data"]["state"], "failed");
        assert_eq!(
            turn.snapshot(&server)["data"]["answer"]["operations"][0]["state"],
            "completed"
        );
        turn.outcome = Some(Err("Provider failed.".into()));
        assert_eq!(turn.snapshot(&server)["data"]["error"], "Provider failed.");
        server.shutdown();
    }
}
