//! Publish expired receipts only after retaining their exact native identity.
use super::{approval::ApprovalPrompt, approval_journal::Phase, *};
use crate::gateways::McpAuthorization;

impl Tools {
    /// Ledger access ends before journal admission. In particular, never call
    /// this from a closure that already holds `with_approval_journal`.
    pub(crate) fn retain_expired_operation(
        &self,
        client: &str,
        operation: &str,
    ) -> Result<bool, Value> {
        let proposal = self.with_ledger(|ledger| ledger.expired_proposal(client, operation));
        let Some(proposal) = proposal else {
            return Ok(false);
        };
        self.record_approval_phase(client, operation, &proposal, Phase::Expired)?;
        Ok(true)
    }

    fn retain_expired_reply(
        &self,
        client: &str,
        operation: Option<&str>,
        reply: &Value,
    ) -> Result<(), Value> {
        // Do not inspect unrelated calls, malformed arguments, scope failures,
        // or conflicting reuse of the operation ID. Only a native expiry
        // receipt establishes that this boundary observed terminal expiry.
        if reply["error"]["code"] != "approval_expired" && reply["data"]["state"] != "expired" {
            return Ok(());
        }
        if let Some(operation) = operation.filter(|id| canonical_uuid(id)) {
            self.retain_expired_operation(client, operation)?;
        }
        Ok(())
    }

    pub(crate) fn call_with_authority<Guard>(
        &self,
        name: &str,
        args: Value,
        client: &str,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Value {
        let operation = args["operationId"]
            .as_str()
            .filter(|id| canonical_uuid(id))
            .map(str::to_owned);
        let reply = self.call_with_authority_inner(name, args, client, authorize);
        let Some(operation) = operation else {
            return reply;
        };
        match self.retain_expired_reply(client, Some(&operation), &reply) {
            Ok(()) => reply,
            Err(error) => error,
        }
    }

    pub(crate) fn prepare_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        action: ApprovalAction,
        args: &Value,
        client: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let prepared = self.prepare_approval_inner(manager, authorization, action, args, client);
        let Some(operation) = args["operationId"].as_str().filter(|id| canonical_uuid(id)) else {
            return prepared;
        };
        if let Ok((reply, _)) = &prepared {
            self.retain_expired_reply(client, Some(operation), reply)?;
        }
        prepared
    }

    pub(crate) fn prepare_conditional_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        action: ApprovalAction,
        args: &Value,
        client: &str,
    ) -> Result<Option<(Value, Option<ApprovalPrompt>)>, Value> {
        let prepared =
            self.prepare_conditional_approval_inner(manager, authorization, action, args, client);
        let Some(operation) = args["operationId"].as_str().filter(|id| canonical_uuid(id)) else {
            return prepared;
        };
        if let Ok(Some((reply, _))) = &prepared {
            self.retain_expired_reply(client, Some(operation), reply)?;
        }
        prepared
    }
}
