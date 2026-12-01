use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::{ControllerIdentityEdit, McpAuthorization};

pub(super) fn validate_arguments(name: &str, args: &Value) -> Result<(), Value> {
    let remembered = text(args, "sourceId")?;
    if !canonical_uuid(remembered) || args.get("observedId").is_some_and(|observed| {
        observed.as_str().is_none_or(|id| id == remembered || !canonical_uuid(id))
    }) {
        return Err(failure("invalid_arguments", "Provide canonical controller UUIDs and distinct identities for reassignment.", false));
    }
    if matches!(name, "controller_reassign" | "controller_forget") {
        let hash = text(args, "expectedInventoryHash")?;
        let valid = hash.strip_prefix("sha256:").is_some_and(|digest| {
            digest.len() == 64 && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
        if !valid {
            return Err(failure("invalid_arguments", "Use the SHA-256 fingerprint from the controller identity preview.", false));
        }
    }
    Ok(())
}

impl Tools {
    pub(super) fn prepare_controller_identity_edit(
        &self, manager: &GatewayManager, authorization: &McpAuthorization, edit: ControllerIdentityEdit,
        args: &Value, client: &str, operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::ControllerIdentity(edit);
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let (plan, evidence) = manager.mcp_controller_identity_preview(edit, args, authorization)
            .map_err(|error| native_error(&error))?;
        let generation_source = if edit == ControllerIdentityEdit::Reassign { "observed" } else { "source" };
        let revision = evidence[generation_source]["generation"].as_str().and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(|| failure("invalid_native_result", "The controller has no connection generation.", false))?;
        let references = &evidence["profileReferences"];
        let pair_label = |key: &str| format!("{} ({})", evidence[key]["name"].as_str().unwrap_or("Controller"),
            evidence[key]["id"].as_str().unwrap_or("unavailable"));
        let retired = references["retired"].as_array().map_or(0, Vec::len);
        let lines = match edit {
            ControllerIdentityEdit::Reassign => format!("Keep remembered identity {}\nMove connection from {}\nSaved profiles assigned to the remembered identity {}\nSaved profiles assigned to the retired identity {retired}",
                pair_label("source"), pair_label("observed"), references["retained"].as_array().map_or(0, Vec::len)),
            ControllerIdentityEdit::Forget => format!("Forget offline identity {}\nSaved profiles assigned to this identity {retired}", pair_label("source")),
        };
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: text(args, "sourceId")?.into(), revision,
            evidence: TargetEvidence::ControllerIdentity { action, plan: Arc::new(plan) },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, lines, proposal)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reassignment_cannot_bypass_native_desktop_approval() {
        let manager = Arc::new(GatewayManager::mcp_test_manager());
        let tools = Tools::new(manager.clone());
        let request = json!({"sourceId":uuid::Uuid::new_v4(),"observedId":uuid::Uuid::new_v4(),
            "expectedInventoryHash":format!("sha256:{}", "a".repeat(64)),"expectedActiveOwner":null,
            "operationId":uuid::Uuid::new_v4()});
        let reply = tools.call("controller_reassign", request.clone(), "fixture");
        assert_eq!(reply["error"]["code"], "approval_required", "{reply}");
        let invalid = tools.call("controller_reassign_preview", json!({"sourceId":request["sourceId"],
            "observedId":request["sourceId"]}), "fixture");
        assert_eq!(invalid["error"]["code"], "invalid_arguments", "{invalid}");
        let mut direct = request;
        direct["command"] = json!("controller_reassign");
        direct["clientId"] = json!("controller-reassignment-fixture");
        let response = manager.mcp_request(direct.clone());
        assert!(response["error"].as_str().is_some_and(|error| error.contains("desktop approval")), "{response}");
        manager.mcp_authorize_client("controller-reassignment-fixture", true);
        let response = manager.request(direct);
        assert!(response["error"].as_str().is_some_and(|error| error.contains("desktop approval")), "{response}");
    }

    #[test]
    fn controller_forget_cannot_bypass_approval_and_distinguishes_uncertain_writes() {
        let manager = Arc::new(GatewayManager::mcp_test_manager());
        let tools = Tools::new(manager.clone());
        let mut request = json!({"sourceId":uuid::Uuid::new_v4(),"expectedActiveOwner":null,
            "expectedInventoryHash":format!("sha256:{}", "a".repeat(64)),"operationId":uuid::Uuid::new_v4()});
        assert_eq!(tools.call("controller_forget", request.clone(), "fixture")["error"]["code"], "approval_required");
        request["command"] = json!("controller_forget");
        request["clientId"] = json!("controller-forget-fixture");
        let direct = manager.mcp_request(request.clone());
        assert!(direct["error"].as_str().unwrap().contains("desktop approval"), "{direct}");
        manager.mcp_authorize_client("controller-forget-fixture", true);
        let registered = manager.request(request);
        assert!(registered["error"].as_str().unwrap().contains("desktop approval"), "{registered}");
        assert_eq!(native_error(osg_controller_input::CONTROLLER_FORGET_OUTCOME_UNCERTAIN)["error"]["code"], "outcome_uncertain");
    }
}
