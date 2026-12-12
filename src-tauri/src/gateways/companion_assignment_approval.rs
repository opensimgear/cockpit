use super::*;
use osg_companion_service::CompanionAssignmentChange;

impl GatewayManager {
    pub(crate) fn mcp_publication_selection_review(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<Option<(osg_companion_service::CompanionSelectionApproval, std::time::Instant)>, String> {
        if request["clientId"].as_str() != Some(authorization.client.as_str()) {
            return Err("MCP approval does not authorize this panel publisher.".into());
        }
        self.check_companion_control_authority(authorization, "companion_publish_commit")?;
        self.companion_host.external_selection_preview(request)
    }

    pub(crate) fn mcp_approved_companion_selection(
        &self,
        request: Value,
        plan: Arc<osg_companion_service::CompanionSelectionApproval>,
        mut authorization: McpAuthorization,
    ) -> Value {
        if request["clientId"].as_str() != Some(authorization.client.as_str())
            || request["command"] != "companion_publish_commit" || request["companion"]["selection"].get("companionIds").is_none() {
            return json!({"ok":false,"error":"MCP approval does not authorize this panel publisher."});
        }
        authorization.approved_companion_selection = Some(plan);
        self.request_checked(request, None, true, Some(authorization))
    }

    pub(crate) fn mcp_companion_assignment_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<CompanionAssignmentChange, String> {
        let command = request["command"]
            .as_str()
            .filter(|command| matches!(*command, "companion_assign" | "companion_unassign" | "companion_takeover"))
            .ok_or("MCP assignment approval requires a canonical companion_assign, companion_unassign, or companion_takeover request.")?;
        if request["clientId"].as_str() != Some(authorization.client.as_str()) {
            return Err("MCP approval does not authorize this assignment requester.".into());
        }
        let _profile = self
            .profile_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        let _game = self
            .game_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        self.check_companion_control_authority(authorization, command)?;
        self.companion_host.companion_assignment_preview(request)
    }

    pub(crate) fn mcp_approved_companion_assignment(
        &self,
        plan: CompanionAssignmentChange,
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
            // Profile restore and shutdown take this same gate before changing
            // durable host ownership.
            let _commit = self
                .storage_commit
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            self.check_companion_control_authority(&authorization, plan.command())?;
            self.companion_host
                .companion_assignment_admitted(&plan, || {
                    // The service invokes this while its SQLite writer is held.
                    if plan.requester() != authorization.client.as_str() {
                        return Err(
                            "MCP approval does not authorize this assignment requester.".into()
                        );
                    }
                    self.check_mcp_authorization(Some(&authorization))
                })
        })();
        match result {
            Ok(state) => json!({"ok":true,"state":{"companions":state}}),
            Err(error) => self.error(&error, None),
        }
    }

    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_companion_assignment(
    ) -> (Self, String, String, String, String) {
        let mut manager = Self::mcp_test_manager();
        let provider = Arc::new(osg_mapping_host::companions::CompanionProvider::new(
            Arc::new(|| 1),
        ));
        let hub =
            osg_companion_service::Hub::new("assignment-approval-host".into(), provider.clone());
        let pair = |id: &str| {
            let offer = hub
                .command(
                    &json!({"command":"companion_pair_offer","kind":"desktop","autoApprove":false}),
                )
                .unwrap();
            let pending = hub.handle_wire(json!({"type":"pair","version":1,"secret":offer["secret"],"companionId":id,"name":id}), &format!("{id}-connection"), hub.now_ms());
            assert_eq!(pending["type"], "pair-pending");
            hub.command(&json!({"command":"companion_approve","requestId":pending["requestId"],"companionId":id})).unwrap();
        };
        pair("assignment-a");
        pair("assignment-b");
        let upload: Value = serde_json::from_str(include_str!(
            "../../../crates/companion-service/tests/fixtures/compiled-toggle-publication.json"
        ))
        .unwrap();
        let mut publication = upload;
        publication["command"] = json!("companion_publish");
        hub.command(&publication).unwrap();
        let publication_hash = publication["publicationHash"].as_str().unwrap().to_owned();
        hub.command(&json!({"command":"companion_assign","instanceId":"assignment-instance","companionId":"assignment-a","publicationHash":publication_hash})).unwrap();
        manager.companion_host = Arc::new(crate::companion_host::Runtime::with_profile_metadata(
            hub,
            provider,
            crate::test_directory().keep(),
        ));
        (
            manager,
            "assignment-a".into(),
            "assignment-b".into(),
            "assignment-instance".into(),
            publication_hash,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assignment_preview_binds_exact_requester_and_canonical_command() {
        let (manager, _, _, instance, hash) =
            GatewayManager::mcp_test_manager_with_companion_assignment();
        let client = "assignment-preview-client";
        manager.mcp_authorize_client(client, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let token = manager
            .companion_host
            .profile_metadata()
            .unwrap()
            .command(&json!({"command":"companion_status"}))
            .unwrap()["snapshotToken"]
            .as_str()
            .unwrap()
            .to_owned();
        let request = json!({"command":"companion_assign","clientId":client,"instanceId":instance,"companionId":"assignment-b","publicationHash":hash,"expectedHostToken":token});
        assert!(manager
            .mcp_companion_assignment_preview(&request, &authorization)
            .is_ok());
        let mut other_requester = request.clone();
        other_requester["clientId"] = json!("other-client");
        assert!(manager
            .mcp_companion_assignment_preview(&other_requester, &authorization)
            .is_err());
        let mut alias = request;
        alias["command"] = json!("companion_disconnect");
        assert!(manager
            .mcp_companion_assignment_preview(&alias, &authorization)
            .is_err());
        manager.shutdown();
    }
}
