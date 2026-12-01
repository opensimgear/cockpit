use super::{bounded_text as prefix, Arc, AssistantRun, Server, STOPPED};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
use uuid::Uuid;

const MAX_TEXT_BYTES: usize = 32 * 1024;
const MAX_EVENTS: usize = 2304;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_TEXT_BUDGET: usize = 1024 * 1024;
const RETAINED_EVENTS: usize = 64;
const RETAINED_BYTES: usize = 256 * 1024;
const PAGE_EVENTS: usize = 4;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Progress {
    request_id: String,
    sequence: usize,
    #[serde(flatten)]
    update: Update,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
enum Update {
    RoundStarted,
    Text {
        text: String,
    },
    ToolStarted {
        tool: String,
        #[serde(rename = "operationId", skip_serializing_if = "Option::is_none")]
        operation_id: Option<String>,
    },
    ToolFinished {
        tool: String,
        state: String,
        #[serde(rename = "operationId", skip_serializing_if = "Option::is_none")]
        operation_id: Option<String>,
    },
}

pub(in crate::mcp) enum ProgressSink {
    Desktop(tauri::ipc::Channel<Progress>),
    Mcp(Arc<Mutex<ProgressLog>>),
}

#[derive(Default)]
pub(in crate::mcp) struct ProgressLog {
    events: VecDeque<(Progress, usize)>,
    bytes: usize,
    truncated: bool,
}

impl ProgressLog {
    fn push(&mut self, event: Progress, bytes: usize) {
        while self.events.len() >= RETAINED_EVENTS || self.bytes + bytes > RETAINED_BYTES {
            let Some((_, removed)) = self.events.pop_front() else {
                self.truncated = true;
                return;
            };
            self.bytes -= removed;
        }
        self.bytes += bytes;
        self.events.push_back((event, bytes));
    }

    pub(in crate::mcp) fn page(&self, after: usize) -> Value {
        let last = self.events.back().map_or(0, |(event, _)| event.sequence);
        let after = after.min(last);
        let first = self.events.front().map(|(event, _)| event.sequence);
        let events: Vec<_> = self
            .events
            .iter()
            .map(|(event, _)| event)
            .filter(|event| event.sequence > after)
            .take(PAGE_EVENTS)
            .collect();
        let next = events.last().map_or(after, |event| event.sequence);
        json!({
            "events":events,"nextSequence":next,"hasMore":next < last,
            "firstAvailableSequence":first,
            "gap":first.is_some_and(|first| first > after + 1),
            "truncated":self.truncated
        })
    }
}

#[derive(Default)]
struct Delivery {
    channel: Option<tauri::ipc::Channel<Progress>>,
    log: Option<Arc<Mutex<ProgressLog>>>,
    sequence: usize,
    bytes: usize,
    text_bytes: usize,
    last_text: String,
    last_sent: Option<Instant>,
    pending_text: Option<String>,
}

#[derive(Clone)]
pub(super) struct Reporter {
    server: Arc<Server>,
    run: AssistantRun,
    request: Uuid,
    delivery: Arc<Mutex<Delivery>>,
}

impl Reporter {
    pub(super) fn new(
        server: Arc<Server>,
        run: AssistantRun,
        request: Uuid,
        sink: Option<ProgressSink>,
    ) -> Self {
        let mut delivery = Delivery::default();
        match sink {
            Some(ProgressSink::Desktop(channel)) => delivery.channel = Some(channel),
            Some(ProgressSink::Mcp(log)) => delivery.log = Some(log),
            None => {}
        }
        Self {
            server,
            run,
            request,
            delivery: Arc::new(Mutex::new(delivery)),
        }
    }

    // Keep the active-run lock through the bounded send: retirement cannot
    // acknowledge completion while a stale progress message is being queued.
    fn with_active(&self, action: impl FnOnce(&mut Delivery)) -> Result<(), String> {
        let current = self
            .server
            .assistant_turn
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let state = self.server.state.lock().unwrap_or_else(|p| p.into_inner());
        if !current
            .as_ref()
            .is_some_and(|turn| turn.request == self.request && turn.run == self.run)
            || !state.permits(&self.run.clone().into(), false)
            || !self.server.manager.mcp_runtime_open()
        {
            return Err(STOPPED.into());
        }
        action(&mut self.delivery.lock().unwrap_or_else(|p| p.into_inner()));
        Ok(())
    }

    pub(super) fn round_started(&mut self) -> Result<(), String> {
        self.with_active(|delivery| {
            delivery.last_text.clear();
            delivery.last_sent = None;
            delivery.pending_text = None;
            delivery.send(self.request, Update::RoundStarted);
        })
    }

    pub(super) fn text(&mut self, text: &str, done: bool) -> Result<(), String> {
        self.with_active(|delivery| {
            let text = prefix(text, MAX_TEXT_BYTES);
            if text == delivery.last_text {
                delivery.pending_text = None;
                return;
            }
            if !done
                && delivery
                    .last_sent
                    .is_some_and(|sent| sent.elapsed() < Duration::from_millis(40))
            {
                delivery.pending_text = Some(text.into());
                return;
            }
            delivery.pending_text = None;
            delivery.send_text(self.request, text.into());
        })
    }

    pub(super) fn flush_text(&self) -> Result<(), String> {
        self.with_active(|delivery| {
            if let Some(text) = delivery.pending_text.take() {
                delivery.send_text(self.request, text);
            }
        })
    }

    pub(super) fn tool_started(
        &mut self,
        tool: &str,
        operation_id: Option<&str>,
    ) -> Result<(), String> {
        self.with_active(|delivery| {
            delivery.send(
                self.request,
                Update::ToolStarted {
                    tool: prefix(tool, 512).into(),
                    operation_id: operation_id.map(|id| prefix(id, 128).into()),
                },
            )
        })
    }

    pub(super) fn tool_finished(
        &mut self,
        tool: &str,
        state: &str,
        operation_id: Option<&str>,
    ) -> Result<(), String> {
        self.with_active(|delivery| {
            delivery.send(
                self.request,
                Update::ToolFinished {
                    tool: prefix(tool, 512).into(),
                    state: prefix(state, 128).into(),
                    operation_id: operation_id.map(|id| prefix(id, 128).into()),
                },
            )
        })
    }
}

impl Delivery {
    fn send_text(&mut self, request: Uuid, text: String) {
        self.last_text.clone_from(&text);
        self.last_sent = Some(Instant::now());
        self.send(request, Update::Text { text });
    }

    fn send(&mut self, request: Uuid, update: Update) {
        if self.channel.is_none() && self.log.is_none() {
            return;
        }
        let is_text = matches!(update, Update::Text { .. });
        let event = Progress {
            request_id: request.to_string(),
            sequence: self.sequence + 1,
            update,
        };
        let Ok(bytes) = serde_json::to_vec(&event) else {
            return;
        };
        if self.sequence >= MAX_EVENTS
            || self.bytes + bytes.len() > MAX_BYTES
            || (is_text && self.text_bytes + bytes.len() > MAX_TEXT_BUDGET)
        {
            if let Some(log) = self.log.as_ref() {
                log.lock().unwrap_or_else(|p| p.into_inner()).truncated = true;
            }
            return;
        }
        self.sequence += 1;
        self.bytes += bytes.len();
        if is_text {
            self.text_bytes += bytes.len();
        }
        // Renderer delivery is advisory. A disconnected renderer must never
        // turn a native operation into a failure or erase its receipt.
        if let Some(log) = self.log.as_ref() {
            log.lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(event, bytes.len());
        } else if self
            .channel
            .as_ref()
            .is_some_and(|channel| channel.send(event).is_err())
        {
            self.channel = None;
        }
    }
}

#[cfg(test)]
#[path = "progress_tests.rs"]
mod tests;
