use super::*;
use crate::gateways::McpAuthorization;
use crate::mcp_tools::DeletePrompt;

impl Server {
    pub(crate) fn bind_approval_window(&self, app: tauri::AppHandle) {
        *self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner()) = Some(app);
    }

    pub(super) fn request_profile_delete(
        self: &Arc<Self>,
        principal: Principal,
        args: Value,
    ) -> Value {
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
        let (reply, prompt) = match self.tools.prepare_profile_delete(&args, &client) {
            Ok(prepared) => prepared,
            Err(error) => return error,
        };
        let app = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let (Some(app), Some(prompt)) = (app, prompt) {
            let Ok(permit) = self.approval_prompt.clone().try_acquire_owned() else {
                return self.tools.retire_delete_proposal(
                    &client,
                    &prompt.operation,
                    &prompt.proposal,
                    true,
                );
            };
            self.show_delete_prompt(&app, principal, authorization, prompt, permit);
        }
        reply
    }

    fn show_delete_prompt(
        self: &Arc<Self>,
        app: &tauri::AppHandle,
        principal: Principal,
        authorization: McpAuthorization,
        prompt: DeletePrompt,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) {
        let server = Arc::downgrade(self);
        let requester = principal.id.clone();
        let DeletePrompt {
            operation,
            proposal,
            profile,
            name,
            revision,
        } = prompt;
        approval_dialog::show(
            app,
            &name,
            &profile,
            revision,
            &requester,
            move |approved| {
                drop(permit);
                if let Some(server) = server.upgrade() {
                    tauri::async_runtime::spawn_blocking(move || {
                        server.resolve_profile_delete(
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

    pub(super) fn resolve_profile_delete(
        &self,
        principal: Principal,
        authorization: McpAuthorization,
        operation: &str,
        proposal: &str,
        approved: bool,
    ) {
        let client = format!("mcp-{}", principal.id);
        if !self.authorized(&principal, true) {
            self.tools
                .retire_delete_proposal(&client, operation, proposal, false);
            return;
        }
        self.tools.decide_profile_delete(
            &self.manager,
            authorization,
            &client,
            operation,
            proposal,
            approved,
        );
    }
}
