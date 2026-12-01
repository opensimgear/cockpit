use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

pub(super) fn validate_arguments(args: &Value) -> Result<(), Value> {
    if crate::gateways::gateway_history_identity(text(args, "id")?).is_none() {
        return Err(failure("invalid_arguments", "Provide a canonical remembered gateway ID.", false));
    }
    Ok(())
}

impl Tools {
    pub(super) fn prepare_gateway_history_approval(
        &self, manager: &GatewayManager, authorization: &McpAuthorization, args: &Value,
        client: &str, operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::GatewayHistoryRemove;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let id = text(args, "id")?;
        let revision = args["expectedRevision"].as_u64()
            .ok_or_else(|| failure("invalid_arguments", "Provide the exact gateway history revision.", false))?;
        let native_client = native_client(client);
        let review = manager.gateway_history_preview(id, &native_client, Some(authorization))
            .map_err(|error| native_error(&error))?;
        if review["revision"] != revision {
            return Err(failure("revision_conflict", "Gateway history changed. Preview the cleanup again.", false));
        }
        if review["eligible"] != true {
            return Err(failure("resource_changed", "Saved profiles use devices in this gateway history. Review their assignments before cleanup.", false));
        }
        let removed = review["removedIds"].as_array().map_or(0, Vec::len);
        let retained = review["retainedIds"].as_array().map_or(0, Vec::len);
        let name = format!("{id}\nRemove {removed} local history entries, including the gateway\nRetain {retained} affected entries with independent routes");
        let proposal = Proposal { id: uuid::Uuid::new_v4().to_string(), target:id.into(), revision,
            evidence: TargetEvidence::GatewayHistoryRemove { client: native_client },
            expires: Instant::now()+Duration::from_secs(120) };
        self.submit_approval(client, operation, signature, action, name, proposal)
    }
}
