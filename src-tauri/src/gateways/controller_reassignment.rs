use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ControllerIdentityEdit {
    Reassign,
    Forget,
}

impl ControllerIdentityEdit {
    pub(crate) fn command(self) -> &'static str {
        match self { Self::Reassign => "controller_reassign", Self::Forget => "controller_forget" }
    }

    pub(crate) fn preview(self) -> &'static str {
        match self { Self::Reassign => "controller_reassign_preview", Self::Forget => "controller_forget_preview" }
    }
}

pub(crate) struct ControllerIdentityPlan {
    edit: ControllerIdentityEdit,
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

    pub(super) fn controller_identity_evidence(&self, edit: ControllerIdentityEdit, request: &Value) -> Result<Value, String> {
        let mut preview = json!({"command":edit.preview(),"sourceId":request["sourceId"]});
        if edit == ControllerIdentityEdit::Reassign {
            preview["observedId"] = request["observedId"].clone();
        }
        let mut evidence = self.controllers.request(&preview)?;
        evidence["profileReferences"] = self.controller_identity_references(edit, request);
        Ok(evidence)
    }

    fn controller_identity_references(&self, edit: ControllerIdentityEdit, request: &Value) -> Value {
        let profiles = self.profiles.lock().unwrap_or_else(|error| error.into_inner());
        let references = |field: &str| profiles.saved_profiles_using_source(request[field].as_str().unwrap_or(""));
        match edit {
            ControllerIdentityEdit::Reassign => json!({"retained":references("sourceId"),"retired":references("observedId")}),
            ControllerIdentityEdit::Forget => json!({"retired":references("sourceId")}),
        }
    }

    pub(crate) fn mcp_controller_identity_preview(
        &self, edit: ControllerIdentityEdit, args: &Value, authorization: &McpAuthorization,
    ) -> Result<(ControllerIdentityPlan, Value), String> {
        let owner = serde_json::from_value(args["expectedActiveOwner"].clone())
            .map_err(|_| "Provide the exact observed active owner or null.")?;
        let _admission = self.profile_admission.read().unwrap_or_else(|error| error.into_inner());
        self.check_mcp_authorization(Some(authorization))?;
        self.check_controller_identity_owner(&owner)?;
        let evidence = self.controller_identity_evidence(edit, args)
            .map_err(|error| format!("Controller inventory evidence changed. {error}"))?;
        if evidence["expectedInventoryHash"] != args["expectedInventoryHash"] {
            return Err("Controller inventory evidence changed. Preview the controller identity again.".into());
        }
        let mut command = json!({"command":edit.command(),"sourceId":args["sourceId"],
            "expectedInventoryHash":args["expectedInventoryHash"],"clientId":authorization.client});
        if edit == ControllerIdentityEdit::Reassign {
            command["observedId"] = args["observedId"].clone();
        }
        let plan = ControllerIdentityPlan {
            edit, command,
            owner,
            references: evidence["profileReferences"].clone(),
        };
        Ok((plan, evidence))
    }

    pub(crate) fn mcp_approved_controller_identity_edit(
        &self, plan: &ControllerIdentityPlan, authorization: McpAuthorization,
    ) -> Value {
        let result: Result<Value, String> = (|| {
            // Hold exclusive admission through the save so profile assignments cannot change after review.
            let _profile = self.profile_admission.write().unwrap_or_else(|error| error.into_inner());
            let _game = self.game_admission.read().unwrap_or_else(|error| error.into_inner());
            let _commit = self.storage_commit.lock().unwrap_or_else(|error| error.into_inner());
            if self.closed.load(Ordering::Acquire) || plan.command["clientId"] != authorization.client {
                return Err("MCP authorization for the controller identity edit is unavailable.".into());
            }
            self.check_controller_identity_owner(&plan.owner)?;
            self.games.guard_request(&plan.command)?;
            if self.controller_identity_references(plan.edit, &plan.command) != plan.references {
                return Err("Controller profile references changed. Preview the controller identity again.".into());
            }
            let authority = self.mcp_authorization_guard(Some(&authorization))?;
            let state = self.controllers.request(&plan.command)?;
            drop(authority);
            self.invalidate_learning();
            if plan.edit == ControllerIdentityEdit::Forget {
                return Ok(json!({"sourceId":plan.command["sourceId"],"profileReferences":plan.references,
                    "forgotten":true,"persisted":true}));
            }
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

    fn check_controller_identity_owner(&self, owner: &Option<crate::profile_session::RunOwner>) -> Result<(), String> {
        let coordinator = self.profile_session.lock().unwrap_or_else(|error| error.into_inner());
        coordinator.check_expected_owner(owner)?;
        coordinator.guard_request("claim")
    }
}
