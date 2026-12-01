//! Read-only native reconciliation. Request IDs only resolve locally issued runs.
use super::{AssistantRun, Deserialize, Serialize, Server, Uuid};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct TrackedOperation {
    request_id: Uuid,
    operation_id: Uuid,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Pending {
    request_id: Uuid,
    operation_id: String,
    title: String,
    summary: String,
    expires_at_ms: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Receipt {
    request_id: Uuid,
    operation_id: Uuid,
    phase: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile_id: Option<Uuid>,
}

#[derive(Serialize)]
pub(crate) struct ApprovalState {
    pending: Option<Pending>,
    receipts: Vec<Receipt>,
}

impl Server {
    pub(super) fn assistant_approval_state(
        &self,
        requests: &[Uuid],
        operations: &[TrackedOperation],
    ) -> Result<ApprovalState, String> {
        if requests.len() > 12 || operations.len() > 128 {
            return Err("Choose up to 12 local assistant requests and 128 operations.".into());
        }
        // Release association storage before taking state/review/ledger locks.
        let associations: Vec<(Uuid, AssistantRun)> = self
            .assistant_approval_runs
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .filter(|(id, _)| {
                requests.contains(id)
                    || operations
                        .iter()
                        .any(|operation| operation.request_id == *id)
            })
            .cloned()
            .collect();
        let pending = self.assistant_pending_review().and_then(
            |(run, operation_id, title, summary, expires_at_ms)| {
                let (request_id, _) = associations
                    .iter()
                    .find(|(id, known)| requests.contains(id) && *known == run)?;
                Some(Pending {
                    request_id: *request_id,
                    operation_id,
                    title,
                    summary,
                    expires_at_ms,
                })
            },
        );
        let receipts = operations
            .iter()
            .filter_map(|operation| {
                let (_, run) = associations
                    .iter()
                    .find(|(id, _)| *id == operation.request_id)?;
                let receipt = self.assistant_operation_receipt(run, operation.operation_id)?;
                let phase = serde_json::to_value(receipt.phase)
                    .ok()?
                    .as_str()?
                    .to_owned();
                Some(Receipt {
                    request_id: operation.request_id,
                    operation_id: operation.operation_id,
                    phase,
                    profile_id: receipt.profile_id,
                })
            })
            .collect();
        Ok(ApprovalState { pending, receipts })
    }
}

#[cfg(test)]
#[path = "approval_state_tests.rs"]
mod tests;
