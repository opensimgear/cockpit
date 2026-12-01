use super::{controller_lifecycle::{canonical_gateway_id, canonical_module_id, native_sha256}, *};
use super::{approval::TargetEvidence, operation_ledger::Proposal};
use crate::gateways::McpAuthorization;

pub(super) fn validate_arguments(name: &str, args: &Value) -> Result<(), Value> {
    let target = &args["target"];
    if target["kind"] == "gateway"
        && (!canonical_gateway_id(text(target, "gatewayId")?, true) || !canonical_module_id(text(target, "moduleId")?))
    {
        return Err(failure("invalid_arguments", "Provide a canonical gateway ID and CAN module ID.", false));
    }
    if matches!(name, "device_actions_state" | "device_action_invoke") && !native_sha256(text(args, "expectedRouteHash")?) {
        return Err(failure("invalid_arguments", "Use the SHA-256 route fingerprint returned by device_actions_list.", false));
    }
    if name == "device_action_invoke" && !text(args, "actionId")?.bytes().all(|byte|
        byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err(failure("invalid_arguments", "Use an advertised action ID.", false));
    }
    Ok(())
}

impl Tools {
    pub(super) fn prepare_standalone_action_approval(
        &self, manager: &GatewayManager, authorization: &McpAuthorization, args: &Value,
        client: &str, operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let approval = ApprovalAction::StandaloneDeviceAction;
        let signature = digest(&json!([approval.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let (plan, action) = manager.prepare_standalone_action(args, authorization).map_err(|error| native_error(&error))?;
        let target = &args["target"];
        let target_label = if target["kind"] == "gateway" {
            format!("Gateway {} · module {}", text(target, "gatewayId")?, text(target, "moduleId")?)
        } else {
            format!("Direct USB module {}", text(target, "key")?)
        };
        let values = action["parameters"].as_array().into_iter().flatten().zip(args["values"].as_array().into_iter().flatten())
            .map(|(parameter, value)| format!("{} = {value}", parameter["id"].as_str().unwrap_or_default()))
            .collect::<Vec<_>>().join(", ");
        let label = action["label"].as_str().unwrap_or_default();
        let action_id = text(args, "actionId")?;
        let endpoint = action["endpoint"].as_str().unwrap_or_default();
        let revision = args["expectedCatalogueRevision"].as_u64().unwrap_or_default();
        let review = format!("{target_label}\n{label} ({action_id}) · endpoint {endpoint}\nCatalogue revision {revision}\nArguments {}",
            if values.is_empty() { "none" } else { &values });
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(), target: "standalone-device-action".into(), revision,
            evidence: TargetEvidence::StandaloneDeviceAction(Arc::new(plan)),
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, approval, review, proposal)
    }
}

pub(super) fn page(mut data: Value, name: &str, args: &Value) -> Result<Value, Value> {
    let (field, unused) = if name == "device_actions_list" { ("actions", "states") } else { ("states", "actions") };
    let object = data.as_object_mut().ok_or_else(||
        failure("invalid_native_result", "The native action result has no typed data.", false))?;
    object.remove(unused);
    object.insert("target".into(), args["target"].clone());
    page_array(&mut data, field, args)?;
    Ok(data)
}

#[cfg(test)]
#[test]
fn raw_mcp_output_actions_require_approval() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "native-standalone-action-fixture";
    for command in ["action_invoke", "action_invoke_owned", "module_usb_actions_invoke", "action_claim",
        "action_claim_current", "action_renew", "action_release"] {
        let request = json!({"command":command,"clientId":client});
        assert!(manager.mcp_request(request.clone())["error"].as_str().unwrap().contains("desktop approval"));
        manager.mcp_authorize_client(client, true);
        assert!(manager.request(request)["error"].as_str().unwrap().contains("desktop approval"));
    }
}
