use super::*;
use crate::gateways::McpAuthorization;
use crate::mcp_tools::{ApprovalAction, ApprovalPrompt, IntegrationChange};

impl Server {
    pub(crate) fn bind_approval_window(&self, app: tauri::AppHandle) {
        *self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(app);
    }

    pub(super) fn request_approval(
        self: &Arc<Self>,
        principal: Principal,
        action: ApprovalAction,
        args: Value,
    ) -> Value {
        let active = self.approval_lifecycle.read().unwrap_or_else(|p| p.into_inner());
        let client = format!("mcp-{}", principal.id);
        let authorization = match self
            .manager
            .mcp_approval_authorization(&mcp_tools::native_client(&client))
        {
            Ok(ticket) if self.authorized(&principal, true) => ticket,
            _ => {
                return mcp_tools::failure(
                    "access_denied",
                    "The requesting credential or listener changed.",
                    false,
                )
            }
        };
        let prepared = if action.is_conditional() {
            match self.tools.prepare_conditional_approval(&self.manager, &authorization, action, &args, &client) {
                Ok(Some(prepared)) => Ok(prepared),
                Ok(None) if self.authorized(&principal, true) => return self.tools.call(action.tool(), args, &client),
                Ok(None) => return mcp_tools::failure("access_denied", "The requesting credential or listener changed.", false),
                Err(error) => Err(error),
            }
        } else {
            self.tools.prepare_approval(&self.manager, &authorization, action, &args, &client)
        };
        let (reply, prompt) = match prepared {
            Ok(prepared) => prepared,
            Err(error) => return error,
        };
        if let Some(prompt) = &prompt {
            if !self.authorized(&principal, true) {
                return self.tools.retire_proposal(&client, &prompt.operation, &prompt.proposal, false);
            }
        }
        let app = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let (Some(app), Some(prompt)) = (app, prompt) {
            let Ok(permit) = self.approval_prompt.clone().try_acquire_owned() else {
                return self.tools.retire_proposal(
                    &client,
                    &prompt.operation,
                    &prompt.proposal,
                    true,
                );
            };
            drop(active);
            if matches!(action, ApprovalAction::CompanionUsbProvision) {
                let needs_password = args["mode"] == "wifi" && args["keepWifiPassword"] != true;
                self.show_usb_provision_review(&app, principal, authorization, prompt, permit, needs_password);
            } else {
                self.show_approval_prompt(&app, principal, authorization, prompt, permit);
            }
        }
        reply
    }

    fn show_approval_prompt(
        self: &Arc<Self>,
        app: &tauri::AppHandle,
        principal: Principal,
        authorization: McpAuthorization,
        prompt: ApprovalPrompt,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) {
        let server = Arc::downgrade(self);
        let requester = principal.id.clone();
        let ApprovalPrompt {
            action,
            operation,
            proposal,
            target,
            name,
            revision,
            ..
        } = prompt;
        approval_dialog::show(
            app,
            action,
            &name,
            &target,
            revision,
            &requester,
            move |approved| {
                drop(permit);
                if let Some(server) = server.upgrade() {
                    tauri::async_runtime::spawn_blocking(move || {
                        server.resolve_approval(
                            principal,
                            authorization,
                            &operation,
                            &proposal,
                            approved,
                        );
                    });
                }
            },
        );
    }

    pub(super) fn resolve_approval(
        self: &Arc<Self>,
        principal: Principal,
        authorization: McpAuthorization,
        operation: &str,
        proposal: &str,
        approved: bool,
    ) {
        self.resolve_approval_with_password(principal, authorization, operation, proposal, approved, None);
    }

    pub(super) fn resolve_approval_with_password(
        self: &Arc<Self>,
        principal: Principal,
        authorization: McpAuthorization,
        operation: &str,
        proposal: &str,
        approved: bool,
        password: Option<String>,
    ) {
        let _active = self.approval_lifecycle.read().unwrap_or_else(|p| p.into_inner());
        let client = format!("mcp-{}", principal.id);
        if !self.authorized(&principal, true) {
            self.tools
                .retire_proposal(&client, operation, proposal, false);
            return;
        }
        self.tools.decide_approval(
            &self.manager,
            authorization,
            &client,
            operation,
            proposal,
            approved,
            password,
            |change, target, revision, expires| match change {
                IntegrationChange::Listener { enabled, port } => self.configure_approved(
                    SettingsUpdate { enabled, port, expected_settings_revision: revision },
                    &principal,
                    expires,
                ),
                IntegrationChange::Revoke => self.revoke_credential_approved(
                    target, revision, &principal, expires,
                ),
                IntegrationChange::Create { name, scope } => self.create_credential_approved(
                    name, scope, revision, &principal, expires,
                ),
                IntegrationChange::Rotate => self.rotate_credential_approved(
                    target, revision, &principal, expires,
                ),
            },
        );
    }
}
