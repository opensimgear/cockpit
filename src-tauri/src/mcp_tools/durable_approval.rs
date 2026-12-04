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
#[path = "durable_approval/tests.rs"]
mod tests;
