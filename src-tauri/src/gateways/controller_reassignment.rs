use super::*;

pub(crate) struct ControllerReassignment {
    command: Value,
    owner: Option<crate::profile_session::RunOwner>,
    references: Value,
}

impl GatewayManager {
    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_reassignment(path: std::path::PathBuf) -> (Self, String, String) {
        let mut manager = Self::mcp_test_manager();
        manager.controllers = Arc::new(osg_controller_input::ControllerService::new(Some(path), false));
        let (remembered, observed) = manager.controllers.seed_reassignment_fixture();
        (manager, remembered, observed)
    }

    pub(super) fn controller_reassignment_evidence(&self, request: &Value) -> Result<Value, String> {
        let mut evidence = self.controllers.request(&json!({"command":"controller_reassign_preview",
            "sourceId":request["sourceId"],"observedId":request["observedId"]}))?;
        evidence["profileReferences"] = self.controller_reassignment_references(request);
        Ok(evidence)
    }

    fn controller_reassignment_references(&self, request: &Value) -> Value {
        let profiles = self.profiles.lock().unwrap_or_else(|error| error.into_inner());
        let references = |field: &str| profiles.saved_profiles_using_source(request[field].as_str().unwrap_or(""));
        json!({"retained":references("sourceId"),"retired":references("observedId")})
    }

    pub(crate) fn mcp_controller_reassignment_preview(
        &self, args: &Value, authorization: &McpAuthorization,
    ) -> Result<(ControllerReassignment, Value), String> {
        let owner = serde_json::from_value(args["expectedActiveOwner"].clone())
            .map_err(|_| "Provide the exact observed active owner or null.")?;
        let _admission = self.profile_admission.read().unwrap_or_else(|error| error.into_inner());
        self.check_mcp_authorization(Some(authorization))?;
        self.check_controller_reassignment_owner(&owner)?;
        let evidence = self.controller_reassignment_evidence(args)
            .map_err(|error| format!("Controller reassignment evidence changed. {error}"))?;
        if evidence["expectedInventoryHash"] != args["expectedInventoryHash"] {
            return Err("Controller reassignment evidence changed. Preview the current connection again.".into());
        }
        let plan = ControllerReassignment {
            command: json!({"command":"controller_reassign","sourceId":args["sourceId"],"observedId":args["observedId"],
                "expectedInventoryHash":args["expectedInventoryHash"],"clientId":authorization.client}),
            owner,
            references: evidence["profileReferences"].clone(),
        };
        Ok((plan, evidence))
    }

    pub(crate) fn mcp_approved_controller_reassignment(
        &self, plan: &ControllerReassignment, authorization: McpAuthorization,
    ) -> Value {
        let result: Result<Value, String> = (|| {
            // Hold exclusive admission through the save so profile assignments cannot change after review.
            let _profile = self.profile_admission.write().unwrap_or_else(|error| error.into_inner());
            let _game = self.game_admission.read().unwrap_or_else(|error| error.into_inner());
            let _commit = self.storage_commit.lock().unwrap_or_else(|error| error.into_inner());
            if self.closed.load(Ordering::Acquire) || plan.command["clientId"] != authorization.client {
                return Err("MCP authorization for controller reassignment is unavailable.".into());
            }
            self.check_controller_reassignment_owner(&plan.owner)?;
            self.games.guard_request(&plan.command)?;
            if self.controller_reassignment_references(&plan.command) != plan.references {
                return Err("Controller reassignment profile references changed. Preview the current connection again.".into());
            }
            let authority = self.mcp_authorization_guard(Some(&authorization))?;
            let state = self.controllers.request(&plan.command)?;
            drop(authority);
            self.invalidate_learning();
            let source = &state["source"];
            Ok(json!({"source":{"id":source["id"],"name":source["name"],"role":source["role"],
                "online":source["online"],"generation":source["generation"]},
                "retiredSourceId":plan.command["observedId"],"profileReferences":plan.references,"persisted":true}))
        })();
        match result {
            Ok(state) => json!({"ok":true,"state":{"controllers":state}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn check_controller_reassignment_owner(&self, owner: &Option<crate::profile_session::RunOwner>) -> Result<(), String> {
        let coordinator = self.profile_session.lock().unwrap_or_else(|error| error.into_inner());
        coordinator.check_expected_owner(owner)?;
        coordinator.guard_request("claim")
    }
}
