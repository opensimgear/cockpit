//! Read-only inspection of the same running server shown in desktop settings.
use super::*;
impl Tools {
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
