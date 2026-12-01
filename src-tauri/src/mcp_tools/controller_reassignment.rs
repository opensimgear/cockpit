use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

pub(super) fn validate_arguments(name: &str, args: &Value) -> Result<(), Value> {
    let remembered = text(args, "sourceId")?;
    let observed = text(args, "observedId")?;
    if remembered == observed || !canonical_uuid(remembered) || !canonical_uuid(observed) {
        return Err(failure("invalid_arguments", "Provide distinct, canonical controller UUIDs.", false));
    }
    if name == "controller_reassign" {
        let hash = text(args, "expectedInventoryHash")?;
        let valid = hash.strip_prefix("sha256:").is_some_and(|digest| {
            digest.len() == 64 && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        });
        if !valid {
            return Err(failure("invalid_arguments", "Use the SHA-256 fingerprint from controller_reassign_preview.", false));
        }
    }
    Ok(())
}

impl Tools {
    pub(super) fn prepare_controller_reassignment(
        &self, manager: &GatewayManager, authorization: &McpAuthorization,
        args: &Value, client: &str, operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::ControllerReassign;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let (plan, evidence) = manager.mcp_controller_reassignment_preview(args, authorization)
            .map_err(|error| native_error(&error))?;
        let revision = evidence["observed"]["generation"].as_str().and_then(|value| value.parse::<u64>().ok())
            .ok_or_else(|| failure("invalid_native_result", "The observed controller has no generation.", false))?;
        let references = &evidence["profileReferences"];
        let pair_label = |key: &str| format!("{} ({})", evidence[key]["name"].as_str().unwrap_or("Controller"),
            evidence[key]["id"].as_str().unwrap_or("unavailable"));
        let lines = format!("Keep remembered identity {}\nMove connection from {}\nSaved profiles assigned to the remembered identity {}\nSaved profiles assigned to the retired identity {}",
            pair_label("source"), pair_label("observed"), references["retained"].as_array().map_or(0, Vec::len),
            references["retired"].as_array().map_or(0, Vec::len));
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: text(args, "sourceId")?.into(), revision,
            evidence: TargetEvidence::ControllerReassign(Arc::new(plan)),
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
}
