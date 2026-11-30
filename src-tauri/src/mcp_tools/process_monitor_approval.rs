use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn prepare_process_monitor_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::ProcessMonitorEnable;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let game_id = text(args, "gameId")?;
        let plan = manager
            .mcp_process_monitor_preview(game_id, authorization)
            .map_err(|error| native_error(&error))?;
        self.submit_approval(
            client,
            operation,
            signature,
            action,
            game_id.to_owned(),
            Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: game_id.into(),
                revision: plan.generation(),
                evidence: TargetEvidence::ProcessMonitor(Arc::new(plan)),
                expires: Instant::now() + Duration::from_secs(120),
            },
        )
    }
}
