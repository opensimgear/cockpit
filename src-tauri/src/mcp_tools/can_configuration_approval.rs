use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::{gateways::McpAuthorization, profile_session::RunOwner};

impl Tools {
    pub(super) fn prepare_can_configuration_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        reset: bool,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::CanConfiguration { reset };
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let owner: Option<RunOwner> = serde_json::from_value(args["expectedActiveOwner"].clone())
            .map_err(|_| {
            failure(
                "invalid_arguments",
                "Provide the exact observed active owner or null.",
                false,
            )
        })?;
        let gateway = text(args, "gatewayId")?;
        let plan = manager
            .mcp_can_configuration_preview(
                gateway,
                text(args, "moduleId")?,
                reset,
                &owner,
                authorization,
            )
            .map_err(|error| native_error(&error))?;
        let name = format!("Gateway {gateway}");
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: plan.module_id().into(),
            revision: plan.revision(),
            evidence: TargetEvidence::CanConfiguration {
                gateway: gateway.into(),
                plan: Arc::new(plan),
                owner,
            },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal)
    }
}
