use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn prepare_integration_removal(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::GameIntegrationRemove;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let target = text(args, "gameId")?;
        let folder = args["userFolder"].as_str().map(str::to_owned);
        let request = integration_removal_request(client, target, folder.as_deref());
        let plan = manager.mcp_integration_removal_preview(&request, authorization)
            .map_err(|error| native_error(&error))?;
        let summary = plan.summary.clone();
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: target.into(),
            revision: plan.library_revision,
            evidence: TargetEvidence::GameIntegrationRemoval { plan, folder },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, summary, proposal)
    }
}

pub(super) fn integration_removal_request(client: &str, game_id: &str, folder: Option<&str>) -> Value {
    let mut request = json!({"command":"game_integration_remove","clientId":native_client(client),"gameId":game_id});
    if let Some(folder) = folder {
        request["userFolder"] = json!(folder);
    }
    request
}
