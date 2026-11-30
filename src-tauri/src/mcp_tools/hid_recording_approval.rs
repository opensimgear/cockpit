use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn prepare_hid_recording_discard(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::HidRecordingDiscard;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let request = select(args, &["interfaceId", "generation"]);
        let plan = manager
            .mcp_hid_recording_discard_preview(&request, authorization)
            .map_err(|error| native_error(&error))?;
        let description = format!("Sealed recording for capture generation {}", plan.generation());
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: plan.interface_id().into(),
            revision: plan.record_count(),
            evidence: TargetEvidence::HidRecordingDiscard(plan),
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, description, proposal)
    }
}
