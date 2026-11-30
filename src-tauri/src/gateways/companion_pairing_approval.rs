use super::*;
use osg_companion_service::PairingApproval;

impl GatewayManager {
    pub(crate) fn mcp_companion_pairing_preview(
        &self, request_id: &str, companion_id: &str, authorization: &McpAuthorization,
    ) -> Result<PairingApproval, String> {
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_companion_control_authority(authorization, "companion_approve")?;
        let plan = self.companion_host.pairing_approval_preview(request_id, companion_id)?;
        check_available(&plan)?;
        Ok(plan)
    }

    pub(crate) fn mcp_approved_companion_pairing(
        &self, plan: PairingApproval, authorization: McpAuthorization,
    ) -> Value {
        let result = (|| {
            let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
            let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
            // Shutdown and restore use this gate to close native effects.
            let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            self.check_companion_control_authority(&authorization, "companion_approve")?;
            check_available(&plan)?;
            self.companion_host.pairing_approve_admitted(&plan, || {
                // Runs inside the service's durable credential transaction.
                self.check_mcp_authorization(Some(&authorization))
            })
        })();
        match result {
            Ok(state) => json!({"ok":true,"state":{"companions":state}}),
            Err(error) => self.error(&error, None),
        }
    }

    pub(super) fn check_companion_control_authority(&self, authorization: &McpAuthorization, command: &str) -> Result<(), String> {
        let action = match command {
            "companion_approve" => "pairing approval",
            "companion_revoke" => "revocation",
            _ => "listener change",
        };
        if authorization.epoch.is_none() {
            return Err(format!("Companion {action} requires a registered MCP client."));
        }
        if self.closed.load(Ordering::Acquire) {
            return Err(format!("Cockpit closed before companion {action}."));
        }
        self.check_mcp_authorization(Some(authorization))?;
        self.profile_session.lock().unwrap_or_else(|p| p.into_inner())
            .guard_request(command)?;
        self.games.guard_request(&json!({"command":command}))
    }

    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_pending_companion() -> (Self, String, String) {
        let mut manager = Self::mcp_test_manager();
        let provider = Arc::new(osg_mapping_host::companions::CompanionProvider::new(Arc::new(|| 1)));
        let hub = osg_companion_service::Hub::new("pairing-approval-host".into(), provider.clone());
        let offer = hub.command(&json!({"command":"companion_pair_offer","kind":"desktop","autoApprove":false})).unwrap();
        let companion = "pending-screen";
        let pending = hub.handle_wire(json!({"type":"pair","version":1,"secret":offer["secret"],"companionId":companion,"name":"Pending screen"}), "pairing-approval-connection", hub.now_ms());
        assert_eq!(pending["type"], "pair-pending");
        manager.companion_host = Arc::new(crate::companion_host::Runtime::with_profile_metadata(
            hub, provider, crate::test_directory().keep(),
        ));
        (manager, pending["requestId"].as_str().unwrap().to_owned(), companion.into())
    }
}

fn check_available(plan: &PairingApproval) -> Result<(), String> {
    if plan.kind() == "esp32" {
        return Err("ESP32 pairing is temporarily unavailable.".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_generic_approval_aliases_cannot_bypass_native_approval() {
        let manager = GatewayManager::mcp_test_manager();
        for registered in [false, true] {
            let client = if registered { "registered-pair-client" } else { "unregistered-pair-client" };
            if registered { manager.mcp_authorize_client(client, true); }
            for command in ["companion_approve", "companion_pair_approve", "pair_approve"] {
                let request = json!({"command":command,"clientId":client,
                    "origin":"desktop","approved":true,"autoApprove":true,
                    "companion":{"requestId":"pending","companionId":"screen","origin":"desktop"}});
                let response = manager.mcp_request(request.clone());
                assert_eq!(response["ok"], false, "{response}");
                assert!(response["error"].as_str().unwrap().contains("desktop approval"));
                if registered {
                    assert!(manager.request(request)["error"].as_str().unwrap().contains("desktop approval"));
                }
            }
        }
        manager.shutdown();
    }

    #[test]
    fn approved_pairing_rechecks_authority_and_consumes_exact_pending_request() {
        let (manager, request, companion) = GatewayManager::mcp_test_manager_with_pending_companion();
        let client = "approved-pair-client";
        manager.mcp_authorize_client(client, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let plan = manager.mcp_companion_pairing_preview(&request, &companion, &authorization).unwrap();
        assert!(manager.mcp_companion_pairing_preview(&request, "other-screen", &authorization).is_err());
        let expired = authorization.clone().valid_until(std::time::Instant::now());
        assert!(manager.mcp_approved_companion_pairing(plan.clone(), expired)["error"].as_str().unwrap().contains("expired"));
        manager.mcp_authorize_client(client, false);
        manager.mcp_authorize_client(client, true);
        assert_eq!(manager.mcp_approved_companion_pairing(plan.clone(), authorization)["ok"], false);
        let current = manager.mcp_approval_authorization(client).unwrap();
        let accepted = manager.mcp_approved_companion_pairing(plan.clone(), current.clone());
        assert_eq!(accepted["ok"], true, "{accepted}");
        assert!(accepted["state"]["companions"]["host"]["clients"].as_array().unwrap()
            .iter().any(|row| row["companionId"] == companion));
        assert_eq!(manager.mcp_approved_companion_pairing(plan, current)["ok"], false);
        manager.shutdown();
    }

    #[test]
    fn stopped_cockpit_rejects_preview_and_commit() {
        let (manager, request, companion) = GatewayManager::mcp_test_manager_with_pending_companion();
        manager.mcp_authorize_client("stopped-pair-client", true);
        let authority = manager.mcp_approval_authorization("stopped-pair-client").unwrap();
        let plan = manager.mcp_companion_pairing_preview(&request, &companion, &authority).unwrap();
        manager.shutdown();
        assert!(manager.mcp_companion_pairing_preview(&request, &companion, &authority).is_err());
        assert!(manager.mcp_approved_companion_pairing(plan, authority)["error"].as_str().unwrap().contains("closed"));
    }
}
