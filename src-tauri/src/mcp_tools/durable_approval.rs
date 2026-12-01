use super::{approval_journal::{CleanupChange, Journal, Phase}, *};
use std::path::Path;

impl Tools {
    pub(crate) fn enable_durable_approvals(&mut self, anchor: &Path, clients: Option<&[String]>) {
        let journal = match clients {
            Some(clients) => Journal::open(anchor, clients),
            None => Err("The authorized credential list is unavailable.".into()),
        };
        if let Ok(journal) = &journal {
            self.with_ledger(|ledger| ledger.recover(journal.records()));
        }
        self.approval_journal = Some(journal.map(Mutex::new));
    }

    // Keep database waits out of the operation ledger lock. Urgent native
    // operations can still reserve their in-memory operation identities.
    pub(super) fn with_approval_journal<R>(
        &self,
        change: impl FnOnce(Option<&mut Journal>) -> Result<R, Value>,
    ) -> Result<R, Value> {
        let Some(journal) = &self.approval_journal else { return change(None); };
        let journal = journal.as_ref().map_err(|_| store_unavailable())?;
        let mut journal = journal.lock().unwrap_or_else(|p| p.into_inner());
        change(Some(&mut journal))
    }

    pub(super) fn record_approval_phase(
        &self, client: &str, operation: &str, proposal: &str, phase: Phase,
    ) -> Result<(), Value> {
        self.with_approval_journal(|journal| {
            if let Some(journal) = journal {
                journal.advance(client, operation, proposal, phase).map_err(|_| store_unavailable())?;
            }
            Ok(())
        })
    }

    pub(super) fn cancel_operation(&self, client: &str, operation: &str) -> Value {
        let reply = self.with_ledger(|ledger| ledger.cancel(client, operation));
        if reply["data"]["state"] == "cancelled" {
            if let Some(proposal) = reply["data"]["proposalId"].as_str() {
                let _ = self.record_approval_phase(client, operation, proposal, Phase::Cancelled);
            }
        }
        reply
    }

    pub(super) fn checkpoint_cleanup(
        &self, client: &str, operation: &str, proposal: &str, change: CleanupChange,
    ) -> Result<(), Value> {
        self.with_approval_journal(|journal| {
            if let Some(journal) = journal {
                journal.checkpoint_cleanup(client, operation, proposal, change)
                    .map_err(|_| store_unavailable())?;
            }
            Ok(())
        })
    }

    pub(super) fn record_approval_result(
        &self, client: &str, operation: &str, proposal: &str, result: &Value,
    ) -> Result<(), Value> {
        self.with_approval_journal(|journal| {
            if let Some(journal) = journal {
                journal.finish(client, operation, proposal, super::operation_ledger::approval_outcome(result),
                    result["data"]["cancellationRequested"].as_bool()).map_err(|_| store_unavailable())?;
            }
            Ok(())
        })
    }
}

pub(super) fn store_unavailable() -> Value {
    failure("operation_store_unavailable",
        "Cockpit could not retain this approval. Inspect the native target before requesting another write.", false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::approval_journal::Record;

    #[test]
    fn interrupted_durable_approval_recovers_as_uncertain_without_new_dispatch() {
        let root = crate::test_directory();
        let path = root.path().join("mcp-v1.json");
        let client = format!("mcp-{}", uuid::Uuid::new_v4());
        let clients = [client.clone()];
        let operation = uuid::Uuid::new_v4().to_string();
        let proposal = uuid::Uuid::new_v4().to_string();
        let args = json!({"operationId":operation,"retentionDays":14});
        let signature = digest(&json!(["activity_settings_save", args]));
        let mut before = Journal::open(&path, &clients).unwrap();
        before.insert(Record {
            client: client.clone(), operation: operation.clone(), signature,
            proposal: proposal.clone(), phase: Phase::Awaiting, cleanup: None,
        }).unwrap();
        before.advance(&client, &operation, &proposal, Phase::Executing).unwrap();
        drop(before);

        let mut tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
        tools.enable_durable_approvals(&path, Some(&clients));
        let receipt = tools.call("operation_status", json!({"operationId":operation}), &client);
        assert_eq!(receipt["data"]["state"], "uncertain");
        assert_eq!(receipt["data"]["proposalId"], proposal);
        let replay = tools.call("activity_settings_save", args, &client);
        assert_eq!(replay["error"]["code"], "outcome_uncertain");
        assert_eq!(tools.call("activity_settings_get", json!({}), &client)["data"]["retentionDays"], 7);
    }

    #[test]
    fn unavailable_approval_history_rejects_writes_and_keeps_profiles_stoppable() {
        let root = crate::test_directory();
        let mut tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
        tools.enable_durable_approvals(&root.path().join("mcp-v1.json"), None);
        let client = format!("mcp-{}", uuid::Uuid::new_v4());
        let operation = || uuid::Uuid::new_v4().to_string();
        let denied = tools.call("profile_create", json!({"name":"Unavailable journal","operationId":operation()}), &client);
        assert_eq!(denied["error"]["code"], "operation_store_unavailable");
        let stop = tools.call("profile_stop", json!({"operationId":operation()}), &client);
        assert_eq!(stop["ok"], true, "{stop}");
    }
}
