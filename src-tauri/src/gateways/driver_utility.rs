use super::*;

impl GatewayManager {
    /// Passive inspection of the fixed installed binary and stopped native owner.
    pub(crate) fn driver_utility_preview(
        &self, id: &str, authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        let _storage = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
        let _authorized = self.mcp_authorization_guard(authorization)?;
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit gateway manager has closed.".into());
        }
        let session = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
        let mut preview = crate::optional_dependencies::configuration_evidence(id)?;
        preview["expectedActiveOwner"] = serde_json::to_value(&session.status().owner)
            .map_err(|error| error.to_string())?;
        let eligibility = if !self.profile_native {
            Err("Driver configuration utility launch requires the native Windows Cockpit.".to_owned())
        } else {
            session.guard_request("claim").and_then(|_| self.guard_retired_recovery())
        };
        if let Err(reason) = eligibility {
            preview["eligible"] = json!(false);
            preview["blockedReason"] = json!(reason);
        }
        Ok(preview)
    }

    /// Only the approval dispatcher can reach this path. Admission, owner,
    /// recovery and authorization stay guarded through the Windows handoff.
    pub(crate) fn mcp_approved_driver_utility(
        &self, id: &str, expected_hash: &str, expected_owner: &Value,
        authorization: McpAuthorization,
    ) -> Value {
        self.driver_utility_approved_with(id, expected_hash, expected_owner, authorization,
            crate::optional_dependencies::launch_reviewed_configuration)
    }

    fn driver_utility_approved_with(
        &self, id: &str, expected_hash: &str, expected_owner: &Value,
        authorization: McpAuthorization,
        launch: impl FnOnce(&str, &str) -> Result<&'static str, String>,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            if authorization.epoch.is_none() {
                return Err("Driver configuration utility launch requires explicit native approval.".into());
            }
            let expected: Option<crate::profile_session::RunOwner> = serde_json::from_value(expected_owner.clone())
                .map_err(|_| "Provide the exact observed active owner or null.")?;
            let _profile = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
            let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
            let _storage = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
            if self.closed.load(Ordering::Acquire) {
                return Err("Cockpit gateway manager has closed.".into());
            }
            if !self.profile_native {
                return Err("Driver configuration utility launch requires the native Windows Cockpit.".into());
            }
            let session = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
            session.check_expected_owner(&expected)?;
            session.guard_request("claim")?;
            self.guard_retired_recovery()?;
            let status = launch(id, expected_hash)?;
            Ok(json!({"id":id,"status":status,"state":status,"launched":status == "launched",
                "expectedUtilityHash":expected_hash,"expectedActiveOwner":expected_owner}))
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"driverUtility":receipt}}),
            Err(error) => self.error(&error,None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_is_passive_and_raw_launch_cannot_bypass_native_approval() {
        let manager = GatewayManager::mcp_test_manager();
        let client = "native-driver-utility-test-client";
        manager.mcp_authorize_client(client,true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let before = manager.driver_utility_preview("vjoy",Some(&authorization)).unwrap();
        assert_eq!(before["id"],"vjoy");
        assert_eq!(before["eligible"],false);
        assert_eq!(before["expectedActiveOwner"],Value::Null);
        assert!(manager.driver_utility_preview("../tool.exe",Some(&authorization)).is_err());
        for request in [
            json!({"command":"optional_driver_utility_launch","clientId":client,"id":"vjoy"}),
            json!({"command":"optional_driver_utility_preview","clientId":client,"id":"vjoy","path":"untrusted.exe"}),
        ] {
            assert_eq!(manager.mcp_request(request.clone())["ok"],false);
            assert_eq!(manager.request(request)["ok"],false);
        }
        let response = manager.mcp_request(json!({"command":"optional_driver_utility_preview","clientId":client,"id":"vjoy"}));
        assert_eq!(response["ok"],true,"{response}");
        assert_eq!(response["state"]["driverUtility"],before);
        let denied = manager.mcp_approved_driver_utility("vjoy", &format!("sha256:{}","0".repeat(64)),
            &Value::Null,authorization.clone());
        assert_eq!(denied["ok"],false);
        assert!(denied["error"].as_str().unwrap().contains("native Windows"));
        let expired = manager.mcp_approved_driver_utility("vjoy", "invalid", &Value::Null,
            authorization.valid_until(std::time::Instant::now()));
        assert_eq!(expired["ok"],false);
        assert!(expired["error"].as_str().unwrap().contains("expired"));
        assert_eq!(manager.driver_utility_preview("vjoy",None).unwrap(),before);
    }

    #[test]
    fn guarded_execution_preserves_cancelled_receipt_and_rejects_stale_owner_without_launch() {
        let mut manager = GatewayManager::mcp_test_manager();
        manager.profile_native = true;
        let client = "native-driver-utility-receipt-client";
        manager.mcp_authorize_client(client,true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let hash = format!("sha256:{}", "0".repeat(64));
        for status in ["launched", "cancelled"] {
            let receipt = manager.driver_utility_approved_with("vjoy", &hash, &Value::Null,
                authorization.clone(), |id, observed_hash| {
                    assert_eq!(id,"vjoy");
                    assert_eq!(observed_hash,hash);
                    Ok(status)
                });
            assert_eq!(receipt["ok"],true,"{receipt}");
            assert_eq!(receipt["state"]["driverUtility"]["status"],status);
            assert_eq!(receipt["state"]["driverUtility"]["launched"],status == "launched");
        }
        let failed = manager.driver_utility_approved_with("hidhide", &hash, &Value::Null,
            authorization.clone(), |_,_| Err("launcher failed safely".into()));
        assert_eq!(failed["ok"],false);
        assert!(failed["error"].as_str().unwrap().contains("launcher failed safely"));
        let stale_owner = json!({"session":"stale","generation":1,"profileId":"stale","profileRevision":1,"gameId":null});
        let rejected = manager.driver_utility_approved_with("vjoy", &hash, &stale_owner,
            authorization, |_,_| panic!("a stale or malformed owner must never launch"));
        assert_eq!(rejected["ok"],false,"{rejected}");
        manager.shutdown();
    }
}
