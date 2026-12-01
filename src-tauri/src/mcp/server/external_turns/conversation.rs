use super::{mcp_tools, ollama, request_id, unknown_conversation, Principal, Server, Turn, Turns, Value};
use serde_json::json;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Conversation {
    pub(super) id: Uuid,
    pub(super) selection: u64,
    pub(super) connection: u64,
}

impl Conversation {
    pub(super) fn from_args(id: Uuid, args: &Value) -> Option<Self> {
        Some(Self {
            id,
            selection: args["selectionRevision"].as_u64()?,
            connection: args["expectedRevision"].as_u64()?,
        })
    }

    fn owns(self, turn: &Turn, owner: &Principal) -> bool {
        turn.conversation == self && turn.run.owner() == Some(owner)
    }

    pub(super) fn history(self, turns: &Turns, owner: &Principal) -> Option<Vec<ollama::HistoryTurn>> {
        let matches = |turn: &&Turn| self.owns(turn, owner) && turn.prompt.is_some();
        if !turns.0.iter().any(|turn| matches(&turn)) {
            return None;
        }
        let mut history = Vec::new();
        let mut bytes = 0;
        for turn in turns.0.iter().rev().filter(matches) {
            let Some(text) = turn.completed_text() else { continue };
            let prompt = turn.prompt.as_deref().expect("retained prompt");
            bytes += prompt.len() + text.len();
            if bytes > ollama::MAX_HISTORY_INPUT_BYTES {
                break;
            }
            history.push(ollama::HistoryTurn { prompt: prompt.into(), text: text.into() });
            if history.len() == ollama::MAX_HISTORY_TURNS {
                break;
            }
        }
        history.reverse();
        Some(history)
    }
}

impl Server {
    pub(super) fn external_conversation_tool(
        &self,
        owner: &Principal,
        name: &str,
        args: &Value,
    ) -> Value {
        let Some(conversation) =
            request_id(args, "conversationId").and_then(|id| Conversation::from_args(id, args))
        else {
            return mcp_tools::failure(
                "invalid_arguments",
                "Provide the canonical conversationId and exact provider revisions.",
                false,
            );
        };
        let mut turns = self.external_turns.lock().unwrap_or_else(|p| p.into_inner());
        if name == "assistant_conversation_clear" {
            let mut receipt_requests = Vec::new();
            for turn in turns.0.iter_mut().filter(|turn| conversation.owns(turn, owner)) {
                receipt_requests.push(turn.request);
                if turn.prompt.is_some() {
                    if turn.outcome.is_none() {
                        turn.stopping = true;
                    }
                    self.stop_ollama(turn.request, Some(&turn.run));
                    turn.clear_context();
                }
            }
            if receipt_requests.is_empty() {
                return unknown_conversation();
            }
            return json!({"ok":true,"data":{"conversationId":conversation.id,
                "state":"cleared","receiptRequestIds":receipt_requests}});
        }

        if !self.desktop_assistant_settings().is_ok_and(|settings| {
            settings.ready_for(conversation.selection, conversation.connection)
        }) {
            return unknown_conversation();
        }
        let mut transcript: Vec<_> = turns.0.iter().rev()
            .filter(|turn| conversation.owns(turn, owner))
            .filter_map(|turn| {
                let prompt = turn.prompt.as_deref()?;
                let mut row = json!({"requestId":turn.request,"prompt":prompt,"state":turn.state()});
                if let Some(text) = turn.completed_text() {
                    row["text"] = json!(text);
                }
                Some(row)
            })
            .take(ollama::MAX_HISTORY_TURNS)
            .collect();
        if transcript.is_empty() {
            return unknown_conversation();
        }
        transcript.reverse();
        json!({"ok":true,"data":{"conversationId":conversation.id,
            "selectionRevision":conversation.selection,"connectionRevision":conversation.connection,
            "turns":transcript}})
    }
}
