use super::*;

impl GatewayManager {
    /// Passive native review. Admission keeps the saved data and exact owner
    /// in one observation; unavailable storage never becomes a default preview.
    pub(crate) fn profile_library_reset_preview(
        &self, authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        let _storage = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
        let _authorized = self.mcp_authorization_guard(authorization)?;
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit gateway manager has closed.".into());
        }
        let session = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
        let owner = serde_json::to_value(&session.status().owner).map_err(|error| error.to_string())?;
        let eligibility = session.guard_request("claim").and_then(|_| self.guard_retired_recovery());
        let evidence = self.profiles.lock().unwrap_or_else(|p| p.into_inner()).reset_evidence();
        let mut preview = match &evidence {
            Ok(evidence) => evidence.clone(),
            Err(_) => json!({"expectedLibraryHash":null,"readOnly":true,"profileCount":null,"profiles":[]}),
        };
        preview["expectedActiveOwner"] = owner;
        preview["eligible"] = json!(eligibility.is_ok() && evidence.is_ok());
        preview["blockedReason"] = json!(eligibility.err().or_else(|| evidence.err()));
        preview["effects"] = json!({"replacesSavedProfiles":true,"clearsLocalAssignments":true,
            "clearsVirtualSlotPins":true,"resetsSelection":true,"createsDefaultProfile":true,
            "changesHardware":false,"clearsRecoveryOwnership":false});
        Ok(preview)
    }

    /// The approval binds exact persisted bytes and ownership. All final checks
    /// stay held through the existing atomic reset and its revision fence.
    pub(crate) fn mcp_approved_profile_reset(
        &self, expected_hash: &str, expected_owner: &Value, authorization: McpAuthorization,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            if authorization.epoch.is_none() {
                return Err("Profile library reset requires explicit native approval.".into());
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
            let session = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
            session.check_expected_owner(&expected)?;
            session.guard_request("claim")?;
            self.guard_retired_recovery()?;
            let mut profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
            let evidence = profiles.reset_evidence()?;
            if evidence["expectedLibraryHash"].as_str() != Some(expected_hash) {
                return Err("Profile library hash conflict: the saved library changed; inspect it again.".into());
            }
            let reset = profiles.request(&json!({"command":"profile_reset","confirm":true}))?;
            self.invalidate_learning();
            Ok(json!({"state":"completed","previousLibraryHash":expected_hash,
                "previousProfileCount":evidence["profileCount"],"profileCount":1,
                "defaultProfileId":osg_profiles::DEFAULT_PROFILE_ID,"profiles":reset}))
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"profileLibraryReset":receipt}}),
            Err(error) => self.error(&error,None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn authorization(manager: &GatewayManager) -> McpAuthorization {
        let client = "native-library-reset-test-client";
        manager.mcp_authorize_client(client,true);
        manager.mcp_approval_authorization(client).unwrap()
    }

    #[test]
    fn reset_rechecks_library_and_preserves_a_rejected_library() {
        let manager = GatewayManager::mcp_test_manager();
        let authority = authorization(&manager);
        let preview = manager.profile_library_reset_preview(Some(&authority)).unwrap();
        assert_eq!(preview["eligible"],true,"{preview}");
        manager.profiles.lock().unwrap().request(&json!({"command":"profile_create","name":"Changed"})).unwrap();
        let rejected = manager.mcp_approved_profile_reset(preview["expectedLibraryHash"].as_str().unwrap(),&Value::Null,authority.clone());
        assert_eq!(rejected["ok"],false,"{rejected}");
        let current = manager.profile_library_reset_preview(Some(&authority)).unwrap();
        assert_eq!(current["profileCount"],2);
        let accepted = manager.mcp_approved_profile_reset(current["expectedLibraryHash"].as_str().unwrap(),&Value::Null,authority);
        assert_eq!(accepted["ok"],true,"{accepted}");
        assert_eq!(accepted["state"]["profileLibraryReset"]["previousProfileCount"],2);
    }

    #[test]
    fn generic_reset_requires_approval_and_preview_does_not_mutate() {
        let manager = GatewayManager::mcp_test_manager();
        let authority = authorization(&manager);
        let before = manager.profile_library_reset_preview(Some(&authority)).unwrap();
        for approved in [false,true] {
            let request = json!({"command":"profile_reset","clientId":authority.client,"confirm":true});
            let response = if approved {manager.request(request)} else {manager.mcp_request(request)};
            assert_eq!(response["ok"],false,"{response}");
        }
        let after = manager.profile_library_reset_preview(Some(&authority)).unwrap();
        assert_eq!(before,after);
        let expired = manager.mcp_approved_profile_reset(before["expectedLibraryHash"].as_str().unwrap(),&Value::Null,
            authority.valid_until(std::time::Instant::now()));
        assert_eq!(expired["ok"],false);
    }
}
