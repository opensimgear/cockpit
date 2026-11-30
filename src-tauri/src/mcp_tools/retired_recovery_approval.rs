use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::{gateways::McpAuthorization, profile_retired_recovery::JournalRef};

impl Tools {
    pub(super) fn prepare_retired_output_acknowledgement(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::RetiredOutputAcknowledge;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let reference = serde_json::from_value(args["reference"].clone()).map_err(|_| {
            failure("invalid_arguments", "Choose the exact observed retained output reference.", false)
        })?;
        let (target, summary, generation) = manager
            .mcp_retired_recovery_acknowledgement_preview(&native_request(client, &reference), authorization)
            .map_err(|error| native_error(&error))?;
        self.submit_approval(client, operation, signature, action, summary, Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target,
            revision: generation,
            evidence: TargetEvidence::RetiredOutput { reference },
            expires: Instant::now() + Duration::from_secs(120),
        })
    }
}

pub(super) fn native_request(client: &str, reference: &JournalRef) -> Value {
    json!({
        "command": "profile_retired_recovery_acknowledge",
        "clientId": native_client(client),
        "reference": reference,
    })
}
