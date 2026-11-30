use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn prepare_game_artwork_reset(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::GameArtworkReset;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let game_id = text(args, "gameId")?;
        let (revision, name) = manager
            .mcp_game_artwork_reset_preview(game_id, authorization)
            .map_err(|error| native_error(&error))?;
        self.submit_approval(
            client,
            operation,
            signature,
            action,
            name,
            Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: game_id.into(),
                revision,
                evidence: TargetEvidence::GameArtworkReset,
                expires: Instant::now() + Duration::from_secs(120),
            },
        )
    }
}
