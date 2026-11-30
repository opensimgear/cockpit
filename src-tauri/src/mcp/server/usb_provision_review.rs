use super::*;
use crate::{gateways::McpAuthorization, mcp_tools::ApprovalPrompt};
use std::time::Instant;
use tauri::{Emitter, Manager};
use tokio::sync::OwnedSemaphorePermit;

const REVIEW_EVENT: &str = "mcp-usb-provision-review";

pub(super) struct Review {
    caller: Caller,
    authorization: McpAuthorization,
    prompt: ApprovalPrompt,
    needs_password: bool,
    _permit: OwnedSemaphorePermit,
}

impl Server {
    pub(super) fn show_usb_provision_review(
        self: &Arc<Self>,
        app: &tauri::AppHandle,
        caller: Caller,
        authorization: McpAuthorization,
        prompt: ApprovalPrompt,
        permit: OwnedSemaphorePermit,
        needs_password: bool,
    ) {
        let proposal = prompt.proposal.clone();
        let remaining = prompt.expires.saturating_duration_since(Instant::now());
        let expires_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .saturating_add(remaining)
            .as_millis() as u64;
        let payload = json!({
            "proposalId":proposal,
            "summary":prompt.name,
            "requester":caller.requester(),
            "needsPassword":needs_password,
            "expiresAtMs":expires_at
        });
        let review = Review {
            caller,
            authorization,
            prompt,
            needs_password,
            _permit: permit,
        };
        {
            let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if !state.permits(&review.caller, true) {
                return;
            }
            *self
                .usb_provision_review
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = Some(review);
        }
        let shown = app.get_webview_window("main").is_some_and(|window| {
            let _ = window.show();
            let _ = window.set_focus();
            window.emit_to("main", REVIEW_EVENT, payload).is_ok()
        });
        if !shown {
            if let Some(review) = self.take_usb_provision_review(&proposal) {
                let client = review.caller.client_key();
                self.tools
                    .retire_proposal(&client, &review.prompt.operation, &proposal, true);
            }
            return;
        }
        let server = Arc::downgrade(self);
        tauri::async_runtime::spawn(async move {
            tokio::time::sleep(remaining).await;
            if let Some(server) = server.upgrade() {
                server.take_usb_provision_review(&proposal);
            }
        });
    }

    fn take_usb_provision_review(&self, proposal: &str) -> Option<Review> {
        let mut slot = self
            .usb_provision_review
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        slot.as_ref()
            .is_some_and(|review| review.prompt.proposal == proposal)
            .then(|| slot.take())
            .flatten()
    }

    pub(super) fn dismiss_usb_provision_review(
        &self,
        client: &str,
        operation: Option<&str>,
    ) {
        let mut slot = self
            .usb_provision_review
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !slot.as_ref().is_some_and(|review| {
            review.caller.client_key() == client
                && operation.is_none_or(|operation| review.prompt.operation == operation)
        }) {
            return;
        }
        let proposal = slot.take().unwrap().prompt.proposal;
        drop(slot);
        if let Some(app) = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            let _ = app.emit_to(
                "main",
                REVIEW_EVENT,
                json!({"proposalId":proposal,"expiresAtMs":0}),
            );
        }
    }

    fn decide_usb_provision_review(
        self: &Arc<Self>,
        proposal: &str,
        approved: bool,
        password: Option<String>,
    ) -> Result<(), String> {
        let mut slot = self
            .usb_provision_review
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let Some(review) = slot
            .as_ref()
            .filter(|review| review.prompt.proposal == proposal)
        else {
            return Err("This USB companion approval is no longer pending.".into());
        };
        if Instant::now() >= review.prompt.expires {
            slot.take();
            return Err("This USB companion approval has expired.".into());
        }
        if password.is_some() != (approved && review.needs_password)
            || password.as_ref().is_some_and(|secret| secret.len() > 64)
        {
            return Err("The local Wi-Fi password must be at most 64 bytes.".into());
        }
        let Review {
            caller,
            authorization,
            prompt,
            ..
        } = slot.take().unwrap();
        drop(slot);
        self.resolve_approval_with_password(
            caller,
            authorization,
            &prompt.operation,
            proposal,
            approved,
            password,
        );
        Ok(())
    }
}

#[tauri::command]
pub async fn mcp_usb_provision_respond(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    proposal_id: String,
    approved: bool,
    password: Option<String>,
) -> Result<(), String> {
    if window.label() != "main"
        || !window.url().ok().is_some_and(|url| {
            crate::local_document(&url, window.app_handle().config().build.dev_url.as_ref())
        })
    {
        return Err("USB companion approval requires the local Cockpit window.".into());
    }
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.decide_usb_provision_review(&proposal_id, approved, password)
    })
    .await
    .map_err(|_| "Cockpit could not record the USB companion decision.")?
}
