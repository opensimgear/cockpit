//! Native integration settings shared by Cockpit and MCP.
use super::*;

/// Management commands require an operator or an authenticated external
/// client. Use the same rule for provider discovery and dispatch.
pub(crate) fn assistant_tool_denial(name: &str) -> Option<&'static str> {
    match name {
        "assistant_ollama_probe" | "assistant_ollama_settings_save" => Some(
            "Manage the Ollama connection from Cockpit settings or an authenticated MCP client.",
        ),
        "assistant_turn_start"
        | "assistant_turn_status"
        | "assistant_turn_stop"
        | "assistant_conversation_get"
        | "assistant_conversation_clear" => Some(
            "Embedded assistant identities cannot manage assistant turns or conversations.",
        ),
        "assistant_api_connection_get"
        | "assistant_api_connection_probe"
        | "assistant_api_connection_remove"
        | "assistant_api_connection_enroll"
        | "assistant_api_connection_probe_draft"
        | "assistant_provider_select" => Some(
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
        let result = if name == "assistant_provider_get" {
            server.desktop_assistant_settings()
        } else {
            let revision = args["expectedRevision"].as_u64()
                .ok_or_else(|| failure("invalid_arguments", "Provide the exact assistant selection revision.", false))?;
            let provider = serde_json::from_value(args["provider"].clone())
                .map_err(|_| failure("invalid_arguments", "Choose an assistant provider.", false))?;
            server.select_desktop_assistant(revision, provider, authorize)
        };
        result.map(|snapshot| json!(snapshot))
            .map_err(|error| failure("provider_settings_failed", &error, false))
    }

    pub(super) fn api_connection<Guard>(
        &self,
        name: &str,
        args: &Value,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Value, Value> {
        let server = self.integration.get().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| failure("unavailable", "The running assistant is unavailable.", false))?;
        if name == "assistant_api_connection_get" {
            return server.chat_completions_settings()
                .map(|snapshot| json!(snapshot))
                .map_err(|error| failure("provider_settings_failed", &error, false));
        }
        let revision = args["expectedRevision"].as_u64()
            .ok_or_else(|| failure("invalid_arguments", "Provide the exact API connection revision.", false))?;
        server.probe_saved_chat_completions(revision, authorize)
            .map(|result| json!(result))
            .map_err(|error| failure("provider_check_failed", &error, false))
    }

    pub(super) fn ollama_configuration<Guard>(&self, name: &str, args: &Value, authorize: impl FnOnce() -> Result<Guard, String>) -> Result<Value, Value> {
        let server = self.integration.get().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| failure("unavailable", "The running assistant is unavailable.", false))?;
        let result = if name == "assistant_ollama_settings_get" {
            server.ollama_settings()
        } else {
            let settings = serde_json::from_value(select(args, &["expectedRevision","enabled","port","model"]))
                .map_err(|_| failure("invalid_arguments", "Invalid Ollama settings.", false))?;
            server.save_ollama_settings(settings, authorize)
        };
        result.map(|snapshot| json!(snapshot)).map_err(|error| failure("provider_settings_failed", &error, false))
    }

    pub(super) fn ollama_diagnostic(&self, name: &str, args: &Value) -> Result<Value, Value> {
        let server = self.integration.get().and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| failure("unavailable", "The running assistant is unavailable.", false))?;
        let port = args["port"].as_u64().and_then(|port| u16::try_from(port).ok())
            .ok_or_else(|| failure("invalid_arguments", "Choose a valid Ollama port.", false))?;
        let result = if name == "assistant_ollama_models" {
            server.ollama_models(port).map(|result| json!(result))
        } else {
            let model = args["model"].as_str()
                .ok_or_else(|| failure("invalid_arguments", "Choose an Ollama model name.", false))?;
            server.ollama_probe(port, model).map(|result| json!(result))
        };
        result.map_err(|error| failure("provider_check_failed", &error, false))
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
