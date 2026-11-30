use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl ApprovalAction {
    pub(crate) fn is_companion_assignment(self) -> bool {
        matches!(self, Self::CompanionAssign | Self::CompanionUnassign | Self::CompanionTakeover)
    }
}

impl Tools {
    pub(super) fn prepare_companion_usb_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        action: ApprovalAction,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let request = json!({
            "command":action.tool(), "clientId":native_client(client),
            "companion":select(args, &["port", "profile", "companionId", "name", "mode", "ssid", "keepWifiPassword", "publicationHash"])
        });
        let (target, summary, evidence) = match action {
            ApprovalAction::CompanionFirmwareFlash => {
                let plan = manager.mcp_companion_firmware_preview(&request, authorization)
                    .map_err(|error| native_error(&error))?;
                ("companion-usb-firmware".into(), plan.summary(),
                    TargetEvidence::CompanionFirmwareFlash(Arc::new(plan)))
            }
            ApprovalAction::CompanionUsbForget => {
                let plan = manager.mcp_companion_usb_forget_preview(&request, authorization)
                    .map_err(|error| native_error(&error))?;
                (plan.companion_id().into(), plan.summary(),
                    TargetEvidence::CompanionUsbForget(Arc::new(plan)))
            }
            ApprovalAction::CompanionUsbProvision => {
                let plan = manager.mcp_companion_usb_provision_preview(&request, authorization)
                    .map_err(|error| native_error(&error))?;
                (plan.companion_id().into(), plan.summary(),
                    TargetEvidence::CompanionUsbProvision(Arc::new(plan)))
            }
            _ => return Err(failure("policy_unavailable", "This tool has no USB approval path.", false)),
        };
        self.submit_approval(client, operation, signature, action, summary, Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target,
            revision: 0,
            evidence,
            expires: Instant::now() + Duration::from_secs(120),
        })
    }

    pub(super) fn prepare_companion_prune(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::CompanionPrune;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let request = Arc::new(json!({
            "command":action.tool(),"clientId":native_client(client),
            "companion":select(args, &["expectedHostToken", "panelIds", "hashes"])
        }));
        let plan = manager.mcp_companion_prune_preview(&request, authorization)
            .map_err(|error| native_error(&error))?;
        let name = plan.summary();
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: "companion-publications".into(),
            revision: plan.revision(),
            evidence: TargetEvidence::CompanionPrune { plan, request },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal)
    }

    pub(super) fn prepare_companion_assignment(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        action: ApprovalAction,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let mut request = select(
            args,
            &[
                "instanceId",
                "companionId",
                "publicationHash",
                "expectedHostToken",
            ],
        );
        request["command"] = json!(action.tool());
        request["clientId"] = json!(native_client(client));
        let plan = manager
            .mcp_companion_assignment_preview(&request, authorization)
            .map_err(|error| native_error(&error))?;
        self.submit_approval(
            client,
            operation,
            signature,
            action,
            plan.summary(),
            Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: plan.instance_id().to_owned(),
                revision: plan.revision(),
                expires: Instant::now() + Duration::from_secs(120),
                evidence: TargetEvidence::CompanionAssignment { action, plan },
            },
        )
    }

    pub(super) fn prepare_companion_pairing(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::CompanionPairing;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let request_id = text(args, "requestId")?;
        let companion_id = text(args, "companionId")?;
        let plan = manager
            .mcp_companion_pairing_preview(request_id, companion_id, authorization)
            .map_err(|error| native_error(&error))?;
        let mut prompt = format!(
            "Reported name {}\nInstallation {}\nType {}",
            safe_label(plan.name()),
            safe_label(plan.companion_id()),
            safe_label(plan.kind()),
        );
        if plan.replaces_credential() {
            prompt
                .push_str("\nReplaces the existing credential and disconnects that installation.");
        }
        self.submit_approval(
            client,
            operation,
            signature,
            action,
            prompt,
            Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: plan.request_id().to_owned(),
                revision: plan.revision(),
                expires: Instant::now() + plan.remaining().min(Duration::from_secs(120)),
                evidence: TargetEvidence::CompanionPairing(plan),
            },
        )
    }

    pub(super) fn prepare_companion_revocation(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::CompanionRevocation;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let plan = manager
            .mcp_companion_revocation_preview(
                text(args, "companionId")?,
                text(args, "expectedHostToken")?,
                authorization,
            )
            .map_err(|error| native_error(&error))?;
        let prompt = format!(
            "Saved name {}\nAssignments to remove {}",
            safe_label(plan.name()),
            plan.assignment_count()
        );
        self.submit_approval(
            client,
            operation,
            signature,
            action,
            prompt,
            Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: plan.companion_id().to_owned(),
                revision: plan.revision(),
                expires: Instant::now() + Duration::from_secs(120),
                evidence: TargetEvidence::CompanionRevocation(plan),
            },
        )
    }
}

fn safe_label(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control()
                || character.is_whitespace()
                || matches!(character, '\u{061c}' | '\u{200e}' | '\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
            {
                ' '
            } else {
                character
            }
        })
        .collect()
}
