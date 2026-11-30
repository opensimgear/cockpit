use super::*;
use crate::games::{IntegrationRemovalAdmission, IntegrationRemovalPlan, IntegrationRemovalRecheck};

impl GatewayManager {
    pub(crate) fn mcp_integration_removal_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<IntegrationRemovalPlan, String> {
        self.check_integration_removal_request(request, authorization)?;
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_integration_removal_authority(authorization)?;
        self.games.integration_removal_preview(request)
    }

    pub(crate) fn mcp_approved_integration_removal(
        self: &Arc<Self>,
        request: Value,
        plan: IntegrationRemovalPlan,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            self.check_integration_removal_request(&request, &authorization)?;
            let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
            let _game = self.game_admission.write().unwrap_or_else(|p| p.into_inner());
            let _shutdown = (!plan.queues_job()).then(|| self.storage_commit.lock().unwrap_or_else(|p| p.into_inner()));
            self.check_integration_removal_authority(&authorization)?;
            let gateway = Arc::downgrade(self);
            let owner = gateway.clone();
            let recheck: IntegrationRemovalRecheck = Arc::new(move || {
                owner.upgrade().ok_or("Cockpit closed before integration removal.")?
                    .check_integration_removal_authority(&authorization)
            });
            let recheck_boundary = recheck.clone();
            let admit: IntegrationRemovalAdmission = Arc::new(move |worker, commit| {
                let manager = gateway.upgrade().ok_or("Cockpit closed before integration removal.")?;
                // The initial synchronous caller already owns these locks.
                let _profile = worker.then(|| manager.profile_admission.read().unwrap_or_else(|p| p.into_inner()));
                let _game = worker.then(|| manager.game_admission.write().unwrap_or_else(|p| p.into_inner()));
                let _shutdown = worker.then(|| manager.storage_commit.lock().unwrap_or_else(|p| p.into_inner()));
                recheck_boundary()?;
                commit()
            });
            self.games.remove_integration_approved(&request, plan, admit, recheck)
        })();
        match result {
            Ok(job_id) => json!({"ok":true,"state":{"integrationRemoval":{
                "gameId":request["gameId"],
                "state":if job_id.is_some() {"queued"} else {"completed"},
                "jobId":job_id
            }}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn check_integration_removal_request(&self, request: &Value, authorization: &McpAuthorization) -> Result<(), String> {
        if request["command"] != "game_integration_remove"
            || request["clientId"].as_str() != Some(authorization.client.as_str())
            || authorization.epoch.is_none()
        {
            return Err("MCP approval does not authorize this integration removal.".into());
        }
        Ok(())
    }

    fn check_integration_removal_authority(&self, authorization: &McpAuthorization) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit closed before integration removal.".into());
        }
        self.check_mcp_authorization(Some(authorization))
    }
}

#[cfg(test)]
#[test]
fn generic_mcp_gateway_requires_approval_to_remove_game_integration() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "integration-removal-client";
    let request = json!({"command":"game_integration_remove","clientId":client,"gameId":"x-plane-11"});
    let unregistered = manager.mcp_request(request.clone());
    assert_eq!(unregistered["ok"], false);
    assert!(unregistered["error"].as_str().unwrap().contains("approval"));
    manager.mcp_authorize_client(client, true);
    let registered = manager.request(request);
    assert_eq!(registered["ok"], false);
    assert!(registered["error"].as_str().unwrap().contains("approval"));
}
