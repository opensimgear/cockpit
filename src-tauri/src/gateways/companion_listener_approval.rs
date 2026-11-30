use super::*;
use crate::companion_host::ListenerApproval;

impl GatewayManager {
    pub(crate) fn mcp_companion_listener_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<ListenerApproval, String> {
        let command = request["command"]
            .as_str()
            .filter(|command| matches!(*command, "companion_enable" | "companion_disable"))
            .ok_or("MCP listener approval requires a canonical companion_enable or companion_disable request.")?;
        if request["clientId"].as_str() != Some(authorization.client.as_str()) {
            return Err("MCP approval does not authorize this listener requester.".into());
        }
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_companion_control_authority(authorization, command)?;
        self.companion_host.listener_approval_preview(request)
    }

    pub(crate) fn mcp_approved_companion_listener(
        &self,
        plan: ListenerApproval,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
            let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
            // Restore and shutdown take this gate before changing durable state.
            let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            if plan.requester() != authorization.client.as_str() {
                return Err("MCP approval does not authorize this listener requester.".into());
            }
            self.check_companion_control_authority(&authorization, plan.command())?;
            self.companion_host.listener_change_admitted(&plan, || {
                // This is the final requester and deadline check inside the writer.
                self.check_mcp_authorization(Some(&authorization))
            })
        })();
        match result {
            Ok(listener) => json!({"ok":true,"state":{"companionListener":listener}}),
            Err(error) => self.error(&error, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generic_mcp_listener_mutations_require_native_approval() {
        let manager = GatewayManager::mcp_test_manager();
        let client = "generic-listener-client";
        manager.mcp_authorize_client(client, true);
        for command in [
            "companion_enable",
            "companion_disable",
            "companion_listener_save",
            "companion_server_start",
            "companion_server_stop",
        ] {
            let response = manager.mcp_request(json!({
                "command": command,
                "clientId": client,
                "companion": {"expectedSettingsRevision": 0, "address":"127.0.0.1", "port":19443,
                    "advertisedHost":"localhost", "discovery":false}
            }));
            assert_eq!(response["ok"], false, "{command}: {response}");
            assert!(response["error"].as_str().unwrap().contains("desktop approval"), "{response}");
        }
        manager.shutdown();
    }

    #[test]
    fn approved_listener_preview_is_bound_to_requester_and_exact_command_shape() {
        let manager = GatewayManager::mcp_test_manager();
        let client = "approved-listener-client";
        manager.mcp_authorize_client(client, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let request = json!({"command":"companion_disable", "clientId":client,
            "companion":{"expectedSettingsRevision":0}});
        assert!(manager.mcp_companion_listener_preview(&request, &authorization).is_ok());
        let mut mismatched = request.clone();
        mismatched["clientId"] = json!("another-client");
        assert!(manager.mcp_companion_listener_preview(&mismatched, &authorization).is_err());
        let mut alias = request;
        alias["command"] = json!("companion_server_stop");
        assert!(manager.mcp_companion_listener_preview(&alias, &authorization).is_err());
        manager.shutdown();
    }
}
