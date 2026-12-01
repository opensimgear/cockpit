use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

pub(super) fn validate_arguments(name: &str, args: &Value) -> Result<(), Value> {
    let gateway = text(args, "gatewayId")?;
    let layout = matches!(name, "gateway_layout_preview" | "gateway_layout_apply");
    if !canonical_gateway_id(gateway, !layout) {
        return Err(failure("invalid_arguments", "Provide a canonical gateway ID for this action.", false));
    }
    if matches!(name, "gateway_controller_preview" | "gateway_controller_change") {
        let module = text(args, "moduleId")?;
        if !canonical_module_id(module) {
            return Err(failure("invalid_arguments", "Provide a canonical CAN module ID.", false));
        }
    }
    let hash_field = match name {
        "gateway_controller_change" => Some("expectedStateHash"),
        "gateway_layout_apply" => Some("expectedLayoutHash"),
        _ => None,
    };
    if let Some(field) = hash_field {
        if !native_sha256(text(args, field)?) {
            return Err(failure("invalid_arguments", "Use the SHA-256 fingerprint returned by the gateway preview.", false));
        }
    }
    Ok(())
}

pub(super) fn canonical_gateway_id(gateway: &str, allow_pico: bool) -> bool {
    gateway.split_once(':').is_some_and(|(backend, serial)| match backend {
        "stm32" => crate::gateways::canonical_id(backend, serial).as_deref() == Some(gateway),
        "pico" if allow_pico => serial.strip_prefix("OSG-PICO-").is_some_and(|id|
            id.len() == 16 && id.bytes().all(|byte| byte.is_ascii_hexdigit()) && id.bytes().any(|byte| byte != b'0')),
        _ => false,
    })
}

pub(super) fn canonical_module_id(module: &str) -> bool {
    lower_hex(module, 32) && module.bytes().any(|byte| byte != b'0') && module.bytes().any(|byte| byte != b'f')
}

pub(super) fn native_sha256(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|digest| lower_hex(digest, 64))
}

fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length && value.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

impl Tools {
    pub(super) fn prepare_controller_lifecycle_approval(
        &self, manager: &GatewayManager, authorization: &McpAuthorization, layout: bool,
        args: &Value, client: &str, operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::GatewayControllerLifecycle { layout };
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let gateway = text(args, "gatewayId")?;
        let (plan, evidence) = manager.prepare_gateway_controller_lifecycle(args, layout, authorization)
            .map_err(|error| native_error(&error))?;
        let mut review = format!("Gateway {gateway}");
        if layout {
            review.push_str("\nPublish the pending USB layout");
            let modules = evidence["modules"].as_array().ok_or_else(||
                failure("invalid_native_result", "The gateway omitted its reviewed layout.", false))?;
            let slot = |value: &Value| value.as_i64().filter(|index| *index >= 0)
                .map_or_else(|| "unregistered".into(), |index| format!("slot {}", index + 1));
            for group in modules.chunks(4) {
                let rows = group.iter().filter(|module| module["activeSlot"] != module["pendingSlot"]
                    || (module["pendingSlot"].as_i64().is_some_and(|index| index >= 0) && module["profileMatch"] == false))
                    .map(|module| format!("{} · {} → {}", module["id"].as_str().unwrap_or_default(),
                        slot(&module["activeSlot"]), slot(&module["pendingSlot"])))
                    .collect::<Vec<_>>();
                if !rows.is_empty() { review.push_str(&format!("\n{}", rows.join(" | "))); }
            }
        } else {
            let module = text(args, "moduleId")?;
            let description = match text(args, "action")? {
                "enable" => "Enable controller",
                "disable" => "Disable controller",
                "update-profile" => "Update controller profile",
                "register" => "Stage controller registration",
                "unregister" => "Stage controller unregistration",
                _ => return Err(failure("invalid_arguments", "Choose a supported controller action.", false)),
            };
            review.push_str(&format!("\n{description}\nModule {module}"));
        }
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: gateway.into(),
            revision: 0,
            evidence: TargetEvidence::GatewayControllerLifecycle { action, plan: Arc::new(plan) },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, review, proposal)
    }
}

#[cfg(test)]
#[test]
fn gateway_controller_raw_mutations_cannot_bypass_desktop_approval() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "gateway-controller-raw-fixture";
    for command in ["enable", "disable", "update-profile", "register", "unregister", "remove", "apply", "reconnect", "save"] {
        let request = json!({"command":command,"gatewayId":"stm32:1234567890abcdefabcdef12","clientId":client});
        let external = manager.mcp_request(request.clone());
        assert!(external["error"].as_str().unwrap().contains("desktop approval"), "{external}");
        manager.mcp_authorize_client(client, true);
        let registered = manager.request(request);
        assert!(registered["error"].as_str().unwrap().contains("desktop approval"), "{registered}");
    }
    assert_eq!(native_error(crate::stm32::CONTROLLER_LIFECYCLE_OUTCOME_UNCERTAIN)["error"]["code"], "outcome_uncertain");
}
