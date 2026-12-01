use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

pub(super) fn validate_arguments(name: &str, args: &Value) -> Result<(), Value> {
    let gateway = text(args, "gatewayId")?;
    let module = text(args, "moduleId")?;
    let hex = |value: &str, len| {
        value.len() == len && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    };
    if gateway.strip_prefix("stm32:").and_then(|serial| crate::gateways::canonical_id("stm32", serial)).as_deref() != Some(gateway)
        || !hex(module, 32) || module.bytes().all(|byte| byte == b'0') || module.bytes().all(|byte| byte == b'f')
    {
        return Err(failure("invalid_arguments", "Provide a canonical STM32 gateway ID and CAN module ID.", false));
    }
    if name == "gateway_module_forget"
        && !text(args, "expectedRosterHash")?.strip_prefix("sha256:").is_some_and(|hash| hex(hash, 64))
    {
        return Err(failure("invalid_arguments", "Use the SHA-256 fingerprint returned by gateway_module_forget_preview.", false));
    }
    Ok(())
}

impl Tools {
    pub(super) fn prepare_gateway_module_forget(
        &self, manager: &GatewayManager, authorization: &McpAuthorization, args: &Value,
        client: &str, operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::GatewayModuleForget;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let gateway = text(args, "gatewayId")?;
        let module = text(args, "moduleId")?;
        let plan = manager.prepare_gateway_module_forget(args, authorization).map_err(|error| native_error(&error))?;
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: module.into(),
            revision: 0,
            evidence: TargetEvidence::GatewayModuleForget(Arc::new(plan)),
            expires: Instant::now() + Duration::from_secs(120),
        };
        let review = format!("Gateway {gateway}\nOffline module {module}");
        self.submit_approval(client, operation, signature, action, review, proposal)
    }
}

#[cfg(test)]
#[test]
fn gateway_module_forget_cannot_bypass_desktop_approval() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let request = json!({"gatewayId":"stm32:1234567890abcdefabcdef12","moduleId":"a".repeat(32),
        "expectedRosterHash":format!("sha256:{}","a".repeat(64)),"expectedActiveOwner":null,
        "operationId":uuid::Uuid::new_v4()});
    assert_eq!(tools.call("gateway_module_forget", request.clone(), "fixture")["error"]["code"], "approval_required");
    let raw = json!({"command":"forget","gatewayId":request["gatewayId"],"moduleId":request["moduleId"],"clientId":"gateway-module-fixture"});
    let external = manager.mcp_request(raw.clone());
    assert!(external["error"].as_str().unwrap().contains("desktop approval"), "{external}");
    manager.mcp_authorize_client("gateway-module-fixture", true);
    let registered = manager.request(raw);
    assert!(registered["error"].as_str().unwrap().contains("desktop approval"), "{registered}");
    assert_eq!(native_error(crate::stm32::MODULE_FORGET_OUTCOME_UNCERTAIN)["error"]["code"], "outcome_uncertain");
}
