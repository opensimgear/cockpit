use super::*;
use super::execution::ApprovalPolicy;
use crate::gateways::McpAuthorization;
use crate::mcp_tools::{ApprovalAction, IntegrationAction, IntegrationChange};

impl Server {
    pub(crate) fn desktop_autostart_status(&self) -> Value {
        let app = self.approval_window.lock().unwrap_or_else(|p| p.into_inner()).clone();
        crate::desktop::autostart_status(app.as_ref())
    }

    pub(crate) fn desktop_autostart_set<Guard>(
        &self,
        enabled: bool,
        expected: &str,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Value, crate::desktop::AutostartError> {
        let app = self.approval_window.lock().unwrap_or_else(|p| p.into_inner()).clone();
        crate::desktop::change_autostart(app.as_ref(), enabled, expected, "mcp", || {
            self.desktop_autostart_admission(authorize)
        })
    }

    pub(crate) fn bind_approval_window(&self, app: tauri::AppHandle) {
        *self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(app);
    }

    pub(super) fn request_approval_with_policy(
        self: &Arc<Self>,
        caller: Caller,
        action: ApprovalAction,
        args: Value,
        approval: ApprovalPolicy,
    ) -> Value {
        let active = self.approval_lifecycle.read().unwrap_or_else(|p| p.into_inner());
        let client = caller.client_key().into_owned();
        let authorization = match self
            .manager
            .mcp_approval_authorization(&mcp_tools::native_client(&client))
        {
            Ok(ticket) if self.caller_authorized(&caller, true) => ticket,
            _ => {
                return mcp_tools::failure(
                    "access_denied",
                    "The requesting identity is no longer authorized.",
                    false,
                )
            }
        };
        let prepared = if action.is_conditional() {
            match self.tools.prepare_conditional_approval(&self.manager, &authorization, action, &args, &client) {
                Ok(Some(prepared)) => Ok(prepared),
                Ok(None) if self.caller_authorized(&caller, true) => return self.tools.call(action.tool(), args, &client),
                Ok(None) => return mcp_tools::failure("access_denied", "The requesting identity is no longer authorized.", false),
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
            if !self.caller_authorized(&caller, true)
                || (!self.manager.mcp_runtime_open() && !matches!(action, ApprovalAction::StorageRestart))
            {
                return self.tools.retire_proposal(&client, &prompt.operation, &prompt.proposal, false);
            }
        }
        if approval == ApprovalPolicy::Automatic {
            if let Some(prompt) = prompt {
                let needs_password = matches!(action, ApprovalAction::CompanionUsbProvision)
                    && args["mode"] == "wifi" && args["keepWifiPassword"] != true;
                if needs_password {
                    self.tools.retire_proposal(&client, &prompt.operation, &prompt.proposal, false);
                    return mcp_tools::failure(
                        "input_required",
                        "Provide the Wi-Fi password through Cockpit before provisioning.",
                        false,
                    );
                }
                drop(active);
                self.resolve_approval_with_password(
                    caller.clone(), authorization, &prompt.operation, &prompt.proposal, true, None,
                );
                if !self.caller_authorized(&caller, false) {
                    return mcp_tools::failure("access_denied", "The Assistant turn was retired.", false);
                }
                let status = self.tools.call("operation_status", json!({"operationId":prompt.operation}), &client);
                return status["data"]["result"].as_object()
                    .map(|_| status["data"]["result"].clone())
                    .unwrap_or(status);
            }
            return reply;
        }
        let window_bound = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some();
        if let (true, Some(prompt)) = (window_bound, prompt) {
            drop(active);
            let needs_password = matches!(action, ApprovalAction::CompanionUsbProvision)
                && args["mode"] == "wifi" && args["keepWifiPassword"] != true;
            if let Err(error) = self.show_approval_review(caller, authorization, prompt, needs_password, approval == ApprovalPolicy::AutoFlagged) {
                return error;
            }
        }
        reply
    }

    #[cfg(test)]
    pub(super) fn resolve_approval(
        self: &Arc<Self>,
        caller: impl Into<Caller>,
        authorization: McpAuthorization,
        operation: &str,
        proposal: &str,
        approved: bool,
    ) {
        self.resolve_approval_with_password(caller.into(), authorization, operation, proposal, approved, None);
    }

    pub(super) fn resolve_approval_with_password(
        self: &Arc<Self>,
        caller: Caller,
        authorization: McpAuthorization,
        operation: &str,
        proposal: &str,
        approved: bool,
        password: Option<String>,
    ) {
        let _active = self.approval_lifecycle.read().unwrap_or_else(|p| p.into_inner());
        let client = caller.client_key().into_owned();
        if !self.caller_authorized(&caller, true) {
            self.tools
                .retire_proposal(&client, operation, proposal, false);
            self.notify_assistant_approval_state();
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
            || self.notify_assistant_approval_state(),
            |change, target, revision, expires, _secret| match change {
                IntegrationChange::Listener { enabled, port } => self.configure_approved(
                    SettingsUpdate { enabled, port, expected_settings_revision: revision },
                    &caller,
                    expires,
                ),
                IntegrationChange::Revoke => self.revoke_credential_approved(
                    target, revision, &caller, expires,
                ),
                IntegrationChange::Create { name, scope } => self.create_credential_approved(
                    name, scope, revision, &caller, expires,
                ),
                IntegrationChange::Rotate => self.rotate_credential_approved(
                    target, revision, &caller, expires,
                ),
            },
        );
        // The dismissal event precedes the native commit. Reconcile again only
        // after its receipt has reached the ledger's actual result.
        self.notify_assistant_approval_state();
    }

}
