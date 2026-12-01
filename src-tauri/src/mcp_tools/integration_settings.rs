//! Native integration settings shared by Cockpit and MCP.
use super::*;

/// Management commands require an operator or an authenticated external
/// client. Use the same rule for provider discovery and dispatch.
pub(crate) fn assistant_tool_denial(name: &str) -> Option<&'static str> {
    match name {
        "assistant_provider_select" | "assistant_models_get" | "assistant_models_save" => Some(
            "Manage assistant providers from Cockpit settings or an authenticated MCP client.",
        ),
        _ => None,
    }
}

impl Tools {
    pub(super) fn desktop_autostart_status(&self) -> Result<Value, Value> {
        let server = self.integration.get().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| failure("unavailable", "The running desktop is unavailable.", false))?;
        Ok(server.desktop_autostart_status())
    }

    pub(super) fn desktop_autostart_set<Guard>(
        &self, args: &Value, authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Value, Value> {
        let server = self.integration.get().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| failure("registration_unavailable", "The running desktop is unavailable.", false))?;
        let enabled = args["enabled"].as_bool()
            .ok_or_else(|| failure("invalid_arguments", "Choose an enabled state.", false))?;
        let expected = text(args, "expectedRegistrationHash")?;
        server.desktop_autostart_set(enabled, expected, authorize)
            .map_err(|error| failure(error.code(), error.message(), false))
    }

    pub(super) fn assistant_provider_selection<Guard>(
        &self,
        name: &str,
        args: &Value,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Value, Value> {
        let server = self.integration.get().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| failure("unavailable", "The running assistant is unavailable.", false))?;
        let revision = |key| args[key].as_u64()
            .ok_or_else(|| failure("invalid_arguments", "Provide the exact Assistant revision.", false));
        let result = match name {
            "assistant_provider_get" => server.desktop_assistant_settings().map(|value| json!(value)),
            "assistant_models_get" => {
                tauri::async_runtime::block_on(server.desktop_assistant_models(
                    revision("selectionRevision")?, revision("connectionRevision")?,
                )).map(|catalogue| json!(catalogue))
            }
            "assistant_models_save" => {
                let models = serde_json::from_value(args["models"].clone())
                    .map_err(|_| failure("invalid_arguments", "Choose the chat and Auto validation models.", false))?;
                server.save_desktop_assistant_models(revision("selectionRevision")?, revision("modelRevision")?, models, authorize)
                    .map(|value| json!(value))
            }
            _ => {
                let provider = serde_json::from_value(args["provider"].clone())
                    .map_err(|_| failure("invalid_arguments", "Choose an assistant provider.", false))?;
                server.select_desktop_assistant(revision("expectedRevision")?, provider, authorize)
                    .map(|value| json!(value))
            }
        };
        result.map_err(|error| failure("provider_settings_failed", &error, false))
    }

    pub(super) fn integration_status(&self) -> Result<Value, Value> {
        let server = self.integration.get().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| failure("unavailable", "The running MCP server is unavailable.", false))?;
        Ok(server.status())
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_write_requires_a_valid_fingerprint_and_a_running_desktop() {
        let manager = Arc::new(GatewayManager::mcp_test_manager());
        let server = crate::mcp::Server::open(manager.clone(), None);
        let tools = Tools::new(manager);
        tools.bind_integration(Arc::downgrade(&server));
        let invalid = json!({"operationId":uuid::Uuid::new_v4(),"enabled":false,"expectedRegistrationHash":"sha256:stale"});
        let reply = tools.call_with_authority("desktop_autostart_set", invalid, "writer", || Ok(()));
        assert_eq!(reply["error"]["code"], "invalid_arguments", "{reply}");
        let valid = json!({"operationId":uuid::Uuid::new_v4(),"enabled":false,"expectedRegistrationHash":format!("sha256:{}", "a".repeat(64))});
        let reply = tools.call_with_authority("desktop_autostart_set", valid, "writer", || Ok(()));
        assert_eq!(reply["error"]["code"], if cfg!(any(windows, target_os = "linux", target_os = "macos")) {
            "registration_unavailable"
        } else {
            "unsupported_platform"
        }, "{reply}");
        server.shutdown();
    }

    #[test]
    fn autostart_read_without_a_desktop_reports_unavailable() {
        let manager = Arc::new(GatewayManager::mcp_test_manager());
        let server = crate::mcp::Server::open(manager.clone(), None);
        let tools = Tools::new(manager);
        tools.bind_integration(Arc::downgrade(&server));
        let reply = tools.call("desktop_autostart_get", json!({}), "reader");
        assert_eq!(reply["ok"], true, "{reply}");
        assert!(reply["data"]["enabled"].is_null());
        assert!(reply["data"]["registrationHash"].is_null());
        assert!(reply["data"]["error"]["code"].is_string());
        assert_eq!(
            tools.call("desktop_autostart_get", json!({"path":"arbitrary"}), "reader")["error"]["code"],
            "invalid_arguments",
        );
        server.shutdown();
    }

    #[test]
    fn direct_dispatch_cannot_issue_or_replace_credentials(){
        let server=crate::mcp::Server::open(Arc::new(GatewayManager::mcp_test_manager()),None);
        let tools=Tools::new(Arc::new(GatewayManager::mcp_test_manager()));tools.bind_integration(Arc::downgrade(&server));let client="integration-settings-test";
        let state=tools.call("mcp_settings_get",json!({}),client);assert_eq!(state["data"]["settingsRevision"],0);
        let args=json!({"operationId":uuid::Uuid::new_v4().to_string(),"name":"Test assistant","scope":"read","expectedSettingsRevision":0});
        let created=tools.call("mcp_credential_create",args,client);
        assert_eq!(created["error"]["code"],"approval_required");
        let id=uuid::Uuid::new_v4().to_string();
        let rotated=tools.call("mcp_credential_rotate",json!({"operationId":uuid::Uuid::new_v4().to_string(),"id":id,"expectedSettingsRevision":0}),client);
        assert_eq!(rotated["error"]["code"],"approval_required");
        assert_eq!(server.status()["settingsRevision"], 0);
        server.shutdown();
    }
}
