use super::*;
use crate::{gateways::McpAuthorization, mcp_tools::ApprovalPrompt};
use std::time::Instant;
use tauri::{Emitter, Manager};
use zeroize::Zeroizing;

const REVIEW_EVENT: &str = "mcp-approval-review";
const ASSISTANT_APPROVAL_EVENT: &str = "assistant-approval-changed";
const NOT_PENDING: &str = "This Cockpit approval is no longer pending.";

pub(super) struct Review {
    caller: Caller,
    authorization: McpAuthorization,
    prompt: ApprovalPrompt,
    needs_password: bool,
    display: Value,
    _expiry: tokio_util::sync::DropGuard,
}

impl Server {
    pub(super) fn show_approval_review(
        self: &Arc<Self>,
        caller: Caller,
        authorization: McpAuthorization,
        prompt: ApprovalPrompt,
        needs_password: bool,
        auto_flagged: bool,
    ) -> Result<(), Value> {
        let client = caller.client_key().into_owned();
        let operation = prompt.operation.clone();
        let proposal = prompt.proposal.clone();
        let (title, approve, decline, mut summary) = approval_dialog::details(
            prompt.action, &prompt.name, &prompt.target, prompt.revision,
        );
        if auto_flagged {
            summary.push_str("\n\n");
            summary.push_str(super::assistant::AUTO_DESTRUCTIVE_NOTE);
        }
        let remaining = prompt.expires.saturating_duration_since(Instant::now());
        let expires_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .saturating_add(remaining)
            .as_millis() as u64;
        let display = json!({
            "proposalId":proposal, "title":title, "summary":summary,
            "requester":caller.requester(), "approveLabel":approve, "declineLabel":decline,
            "needsPassword":needs_password, "expiresAtMs":expires_at
        });

        let expiry = CancellationToken::new();
        let review = Review {
            caller, authorization, prompt, needs_password, display,
            _expiry: expiry.clone().drop_guard(),
        };
        let admitted = {
            // Retirement updates caller state before dismissing its review.
            // Checking both here also fences cancellation during proposal preparation.
            let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let mut slot = self.approval_review.lock().unwrap_or_else(|p| p.into_inner());
            if !state.permits(&review.caller, true)
                || !self.tools.approval_pending_in_memory(&client, &operation, &proposal)
            {
                Err(false)
            } else if slot.as_ref().is_some_and(|current| self.review_pending(current)) {
                Err(true)
            } else {
                *slot = Some(review);
                Ok(())
            }
        };
        if let Err(busy) = admitted {
            return Err(self.tools.retire_proposal(&client, &operation, &proposal, busy));
        }

        self.notify_approval_review(true);
        let server = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            tokio::select! {
                _ = expiry.cancelled() => {}
                _ = tokio::time::sleep(remaining) => {
                    if let Some(server) = server.upgrade() {
                        // Retain expiry before publishing the native invalidation.
                        // Failure still removes the local authority; later receipt
                        // reads explicitly report operation_store_unavailable.
                        let _ = tauri::async_runtime::spawn_blocking(move || {
                            let _ = server.tools.retain_expired_operation(&client, &operation);
                            server.remove_review(|review| review.prompt.proposal == proposal);
                        }).await;
                    }
                }
            }
        });
        Ok(())
    }

    fn review_pending(&self, review: &Review) -> bool {
        let client = review.caller.client_key();
        self.tools.approval_pending_in_memory(&client, &review.prompt.operation, &review.prompt.proposal)
    }

    pub(super) fn notify_approval_review(&self, show: bool) {
        let app = self.approval_window.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(app) = app {
            if show {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            let _ = app.emit_to("main", REVIEW_EVENT, ());
            let _ = app.emit_to("main", ASSISTANT_APPROVAL_EVENT, ());
        }
    }

    pub(super) fn notify_assistant_approval_state(&self) {
        let app = self.approval_window.lock().unwrap_or_else(|p| p.into_inner()).clone();
        if let Some(app) = app {
            let _ = app.emit_to("main", ASSISTANT_APPROVAL_EVENT, ());
        }
    }

    fn remove_review(&self, matches: impl FnOnce(&Review) -> bool) {
        let removed = {
            let mut slot = self.approval_review.lock().unwrap_or_else(|p| p.into_inner());
            if !slot.as_ref().is_some_and(matches) {
                return;
            }
            slot.take()
        };
        drop(removed);
        self.notify_approval_review(false);
    }

    pub(super) fn dismiss_approval_review(&self, client: &str, operation: Option<&str>) {
        self.remove_review(|review| {
            review.caller.client_key() == client
                && operation.is_none_or(|operation| review.prompt.operation == operation)
        });
    }

    pub(super) fn dismiss_restore_reviews(&self) {
        self.remove_review(|review| {
            !matches!(review.prompt.action, mcp_tools::ApprovalAction::StorageRestart)
        });
    }

    fn pending_approval_review(&self) -> Option<Value> {
        let mut slot = self.approval_review.lock().unwrap_or_else(|p| p.into_inner());
        if slot.as_ref().is_some_and(|review| !self.review_pending(review)) {
            let review = slot.take().expect("checked review");
            drop(slot);
            self.tools.approval_pending(&review.caller.client_key(), &review.prompt.operation, &review.prompt.proposal);
            drop(review);
            self.notify_approval_review(false);
            return None;
        }
        slot.as_ref().map(|review| review.display.clone())
    }

    pub(super) fn decide_approval_review(
        self: &Arc<Self>,
        proposal: &str,
        approved: bool,
        password: Option<String>,
    ) -> Result<(), String> {
        let mut password = password.map(Zeroizing::new);
        let review = {
            let mut slot = self.approval_review.lock().unwrap_or_else(|p| p.into_inner());
            let review = slot.as_ref()
                .filter(|review| review.prompt.proposal == proposal)
                .ok_or(NOT_PENDING)?;
            if !self.review_pending(review) {
                let review = slot.take().expect("checked review");
                drop(slot);
                self.tools.approval_pending(&review.caller.client_key(), &review.prompt.operation, &review.prompt.proposal);
                drop(review);
                self.notify_approval_review(false);
                return Err(NOT_PENDING.into());
            }
            if password.is_some() != (approved && review.needs_password)
                || password.as_ref().is_some_and(|secret| secret.len() > 64) {
                return Err("Supply a local Wi-Fi password of at most 64 bytes only when requested.".into());
            }
            slot.take().expect("checked review")
        };
        let Review { caller, authorization, prompt, .. } = review;
        self.notify_approval_review(false);
        self.resolve_approval_with_password(
            caller, authorization, &prompt.operation, proposal, approved,
            password.as_mut().map(|secret| std::mem::take(&mut **secret)),
        );
        Ok(())
    }

    /// Only native Review details, scoped to its exact, still-authorized run.
    pub(super) fn assistant_pending_review(&self) -> Option<(AssistantRun, String, String, String, u64)> {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let slot = self.approval_review.lock().unwrap_or_else(|p| p.into_inner());
        let review = slot.as_ref()?;
        let Caller::Assistant(run) = &review.caller else { return None };
        if !state.permits(&review.caller, true) || !self.review_pending(review)
            || review.prompt.expires <= Instant::now() {
            let client = review.caller.client_key().into_owned();
            let operation = review.prompt.operation.clone();
            drop(slot);
            drop(state);
            let _ = self.tools.retain_expired_operation(&client, &operation);
            return None;
        }
        Some((run.clone(), review.prompt.operation.clone(), review.display["title"].as_str()?.into(), review.display["summary"].as_str()?.into(),
            review.display["expiresAtMs"].as_u64()?))
    }
}

fn require_local_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main" && window.url().ok().is_some_and(|url| {
        crate::local_document(&url, window.app_handle().config().build.dev_url.as_ref())
    }) {
        return Ok(());
    }
    Err("Approval review requires the local Cockpit window.".into())
}

#[tauri::command]
pub async fn mcp_approval_review(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Option<Value>, String> {
    require_local_window(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.pending_approval_review())
        .await.map_err(|_| "Cockpit could not read the pending approval.".into())
}

#[tauri::command]
pub async fn mcp_approval_respond(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    proposal_id: String,
    approved: bool,
    password: Option<String>,
) -> Result<(), String> {
    require_local_window(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.decide_approval_review(&proposal_id, approved, password)
    }).await.map_err(|_| "Cockpit could not record the approval decision.")?
}

#[cfg(test)]
#[path = "approval_review_tests.rs"]
mod tests;
