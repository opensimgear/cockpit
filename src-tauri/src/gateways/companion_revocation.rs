use super::*;
use osg_companion_service::CompanionRevocation;

impl GatewayManager {
    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_paired_companion() -> (Self, String) {
        let (manager, request, companion) = Self::mcp_test_manager_with_pending_companion();
        let client = "native-revoke-fixture";
        manager.mcp_authorize_client(client, true);
        let authority = manager.mcp_approval_authorization(client).unwrap();
        let plan = manager
            .mcp_companion_pairing_preview(&request, &companion, &authority)
            .unwrap();
        let approved = manager.mcp_approved_companion_pairing(plan, authority);
        assert_eq!(approved["ok"], true, "{approved}");
        (manager, companion)
    }

    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_offline_companion() -> (Self, String) {
        let (manager, companion) = Self::mcp_test_manager_with_paired_companion();
        let hub = manager.companion_host.hub().unwrap();
        hub.disconnect_connection("pairing-approval-connection", hub.now_ms());
        (manager, companion)
    }

    pub(crate) fn mcp_companion_revocation_preview(
        &self,
        companion_id: &str,
        expected_host_token: &str,
        authorization: &McpAuthorization,
    ) -> Result<CompanionRevocation, String> {
        let _profile = self
            .profile_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        let _game = self
            .game_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        self.check_companion_control_authority(authorization, "companion_revoke")?;
        self.companion_host
            .revocation_preview(companion_id, expected_host_token)
    }

    pub(crate) fn mcp_approved_companion_revocation(
        &self,
        plan: CompanionRevocation,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            let _profile = self
                .profile_admission
                .read()
                .unwrap_or_else(|p| p.into_inner());
            let _game = self
                .game_admission
                .read()
                .unwrap_or_else(|p| p.into_inner());
            let _commit = self
                .storage_commit
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            self.check_companion_control_authority(&authorization, "companion_revoke")?;
            self.companion_host
                .revoke_admitted(&plan, || self.check_mcp_authorization(Some(&authorization)))
        })();
        match result {
            Ok(state) => json!({"ok":true,"state":{"companions":state}}),
            Err(error) => self.error(&error, None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paired_fixture() -> (GatewayManager, String, String) {
        let (manager, companion) = GatewayManager::mcp_test_manager_with_paired_companion();
        let host_token = manager
            .companion_host
            .hub()
            .unwrap()
            .command(&json!({"command":"companion_status"}))
            .unwrap()["snapshotToken"]
            .as_str()
            .unwrap()
            .to_owned();
        (manager, companion, host_token)
    }

    #[test]
    fn generic_mcp_companion_revocation_requires_native_approval() {
        let (manager, companion, _) = paired_fixture();
        let client = "generic-revoke-client";
        manager.mcp_authorize_client(client, true);
        for command in ["companion_revoke"] {
            let response = manager.mcp_request(json!({
                "command": command,
                "clientId": client,
                "companionId": companion,
            }));
            assert_eq!(response["ok"], false, "{response}");
            assert!(
                response["error"]
                    .as_str()
                    .unwrap()
                    .contains("desktop approval")
            );
        }
        manager.shutdown();
    }

    #[test]
    fn approved_revocation_rechecks_ticket_and_exact_host_snapshot() {
        let (manager, companion, host_token) = paired_fixture();
        let client = "approved-revoke-client";
        manager.mcp_authorize_client(client, true);
        let authority = manager.mcp_approval_authorization(client).unwrap();
        let plan = manager
            .mcp_companion_revocation_preview(&companion, &host_token, &authority)
            .unwrap();
        assert!(
            manager
                .mcp_companion_revocation_preview(&companion, "stale-host-token", &authority)
                .is_err()
        );

        let expired = authority.clone().valid_until(std::time::Instant::now());
        let response = manager.mcp_approved_companion_revocation(plan.clone(), expired);
        assert_eq!(response["ok"], false, "{response}");
        assert!(response["error"].as_str().unwrap().contains("expired"));

        manager.mcp_authorize_client(client, false);
        manager.mcp_authorize_client(client, true);
        let response = manager.mcp_approved_companion_revocation(plan.clone(), authority);
        assert_eq!(response["ok"], false, "{response}");

        let current = manager.mcp_approval_authorization(client).unwrap();
        let revoked = manager.mcp_approved_companion_revocation(plan, current);
        assert_eq!(revoked["ok"], true, "{revoked}");
        let receipt = &revoked["state"]["companions"]["companionRevocation"];
        assert_eq!(receipt["revoked"], true);
        assert!(receipt["cleanupDiagnostic"].is_null());
        manager.shutdown();
    }

    #[test]
    fn stopped_cockpit_rejects_revocation_preview_and_commit() {
        let (manager, companion, host_token) = paired_fixture();
        manager.mcp_authorize_client("stopped-revoke-client", true);
        let authority = manager
            .mcp_approval_authorization("stopped-revoke-client")
            .unwrap();
        let plan = manager
            .mcp_companion_revocation_preview(&companion, &host_token, &authority)
            .unwrap();
        manager.shutdown();
        assert!(
            manager
                .mcp_companion_revocation_preview(&companion, &host_token, &authority)
                .is_err()
        );
        let response = manager.mcp_approved_companion_revocation(plan, authority);
        assert_eq!(response["ok"], false);
        assert!(response["error"].as_str().unwrap().contains("closed"));
    }
}
