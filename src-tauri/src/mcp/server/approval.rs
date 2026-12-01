use super::*;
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
        crate::desktop::change_autostart(app.as_ref(), enabled, expected, "mcp", authorize)
    }

    pub(crate) fn bind_approval_window(&self, app: tauri::AppHandle) {
        *self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(app);
    }

    pub(super) fn request_approval(
        self: &Arc<Self>,
        caller: Caller,
        action: ApprovalAction,
        args: Value,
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
        let window_bound = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some();
        if let (true, Some(prompt)) = (window_bound, prompt) {
            drop(active);
            let needs_password = matches!(action, ApprovalAction::CompanionUsbProvision)
                && args["mode"] == "wifi" && args["keepWifiPassword"] != true
                || matches!(action, ApprovalAction::Integration(
                    IntegrationAction::ApiProviderEnroll | IntegrationAction::ApiProviderProbeDraft
                ));
            if let Err(error) = self.show_approval_review(caller, authorization, prompt, needs_password) {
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
            self.notify_ollama_approval_state();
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
            || self.notify_ollama_approval_state(),
            |change, target, revision, expires, secret| match change {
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
                IntegrationChange::ApiProviderRemove =>
                    self.remove_api_provider_approved(revision, &caller, expires),
                IntegrationChange::ApiProviderEnroll { endpoint, model } =>
                    self.enroll_api_provider_approved(endpoint, model, revision, &caller, expires, secret),
                IntegrationChange::ApiProviderProbeDraft { endpoint, model } => {
                    let key = zeroize::Zeroizing::new(secret.ok_or("Enter an API key in the trusted Cockpit review.")?);
                    self.probe_draft_chat_completions(revision, &endpoint, &model, &key, || {
                        self.api_provider_authority(&caller, expires)
                    }).map(|probe| json!(probe))
                }
            },
        );
        // The dismissal event precedes the native commit. Reconcile again only
        // after its receipt has reached the ledger's actual result.
        self.notify_ollama_approval_state();
    }

    fn remove_api_provider_approved(
        &self,
        revision: u64,
        caller: &Caller,
        expires: std::time::Instant,
    ) -> Result<Value, String> {
        self.remove_chat_completions_settings_before(revision, Some(expires), || {
            self.api_provider_authority(caller, expires)
        }).map(|snapshot| json!(snapshot))
    }

    fn api_provider_authority(
        &self,
        caller: &Caller,
        expires: std::time::Instant,
    ) -> Result<std::sync::MutexGuard<'_, State>, String> {
        if !matches!(caller, Caller::Http(_)) {
            return Err("Manage the API connection from Cockpit settings or an authenticated MCP client.".into());
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        self.refresh_credentials(&mut state)?;
        self.check_admin_approval(&state, Some((caller, expires)))?;
        Ok(state)
    }

    fn enroll_api_provider_approved(
        &self,
        endpoint: String,
        model: String,
        revision: u64,
        caller: &Caller,
        expires: std::time::Instant,
        secret: Option<String>,
    ) -> Result<Value, String> {
        let mut key = zeroize::Zeroizing::new(secret.ok_or("Enter an API key in the trusted Cockpit review.")?);
        let authorize = || self.api_provider_authority(caller, expires);
        let update = chat_completions::settings::Update {
            expected_revision: revision,
            endpoint,
            model,
            api_key: std::mem::take(&mut *key),
        };
        self.save_chat_completions_settings_before(
            update,
            Some(expires),
            || {
                let _authority = authorize()?;
                let _admission = self.manager.mcp_settings_admission()?;
                Ok(())
            },
            authorize,
        ).map(|snapshot| json!(snapshot))
    }
}
