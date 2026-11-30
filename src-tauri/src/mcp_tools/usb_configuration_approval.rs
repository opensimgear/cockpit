use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::{gateways::McpAuthorization, module_usb::UsbRouteToken, profile_session::RunOwner};

impl Tools {
    pub(super) fn prepare_usb_configuration_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        reset: bool,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::UsbConfiguration { reset };
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let route: UsbRouteToken = serde_json::from_value(args["route"].clone()).map_err(|_| {
            failure(
                "invalid_arguments",
                "Provide the exact observed USB route.",
                false,
            )
        })?;
        let owner: Option<RunOwner> = serde_json::from_value(args["expectedActiveOwner"].clone())
            .map_err(|_| {
            failure(
                "invalid_arguments",
                "Provide the exact observed active owner or null.",
                false,
            )
        })?;
        let plan = manager
            .mcp_usb_configuration_preview(text(args, "key")?, route, reset, &owner, authorization)
            .map_err(|error| native_error(&error))?;
        let route = plan.route();
        let name = format!(
            "Module {}\nBoot {} · connection generation {}",
            route.module_id, route.boot, route.connection_generation
        );
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: plan.key().into(),
            revision: u64::from(route.configuration_generation),
            evidence: TargetEvidence::UsbConfiguration {
                plan: Arc::new(plan),
                owner,
            },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal)
    }
}
