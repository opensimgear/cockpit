use super::*;

impl GatewayManager {
    pub(crate) fn device_history_preview(
        &self, id: &str, client: &str, authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) || !crate::protocol::identifier(client, 16, 80)
            || authorization.is_some_and(|ticket| ticket.client != client)
        {
            return Err("Device history authorization is unavailable.".into());
        }
        let _admission = self.profile_admission.read().unwrap_or_else(|error| error.into_inner());
        self.check_mcp_authorization(authorization)?;
        self.ui_preferences.device_history_preview(id)
    }

    pub(crate) fn mcp_approved_device_history_remove(
        &self, id: &str, revision: u64, client: &str, authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            let _admission = self.profile_admission.read().unwrap_or_else(|error| error.into_inner());
            let _commit = self.storage_commit.lock().unwrap_or_else(|error| error.into_inner());
            if self.closed.load(Ordering::Acquire) || authorization.client != client {
                return Err("Device history authorization is unavailable.".into());
            }
            let _authority = self.mcp_authorization_guard(Some(&authorization))?;
            self.ui_preferences.remove_device_history(id, revision)
        })();
        self.device_history_response(result)
    }

    pub(super) fn device_history_response(&self, result: Result<Value, String>) -> Value {
        match result {
            Ok(device_history) => json!({"ok":true,"state":{"deviceHistory":device_history}}),
            Err(error) => self.error(&error, None),
        }
    }
}
