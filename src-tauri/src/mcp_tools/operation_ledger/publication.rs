use super::{assistant_client, Completed, Lane, Ledger, Operation, State};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use uuid::Uuid;

// One maximum-size publication at the native chunk size, shared by all
// uploads from this client. Never evict identities to make room.
const MAX_RECEIPTS: usize = 13 * 1024 * 1024 / 8192;

pub(super) type Receipts = BTreeMap<Uuid, Receipt>;

pub(super) struct Receipt {
    signature: Box<str>,
    received: u32,
}

fn acknowledgement(id: &str, received: u32) -> Value {
    json!({"ok":true,"operationId":id,"data":{"received":received}})
}

impl Ledger {
    // Admission always uses the ordinary quota. Only a verified success can
    // free its slot. Errors, in-flight work, changed response shapes and
    // overflow keep the normal receipt and its original capacity charge.
    pub(super) fn retain_completed_chunk(
        &mut self,
        client: &str,
        id: &str,
        result: &Value,
    ) -> bool {
        let Some(received) = result["data"]["received"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
        else {
            return false;
        };
        let Ok(operation) = Uuid::parse_str(id) else {
            return false;
        };
        if operation.to_string() != id
            || *result != acknowledgement(id, received)
            || self
                .publication_chunks
                .get(client)
                .is_some_and(|chunks| chunks.len() >= MAX_RECEIPTS)
        {
            return false;
        }
        let Some(entries) = (if assistant_client(client) {
            self.assistant.active(client).map(|run| &mut run.operations)
        } else {
            self.clients.get_mut(client)
        }) else {
            return false;
        };
        let Some(entry) = entries.get(id) else {
            return false;
        };
        if entry.lane != Lane::Regular
            || !matches!(entry.state, State::Pending)
            || entry.signature.len() != 64
        {
            return false;
        }
        let signature = entries
            .remove(id)
            .expect("checked pending operation")
            .signature
            .into_boxed_str();
        self.publication_chunks
            .entry(client.into())
            .or_default()
            .insert(
                operation,
                Receipt {
                    signature,
                    received,
                },
            );
        true
    }

    pub(super) fn completed_chunk(&self, client: &str, id: &str) -> Option<Operation> {
        let chunks = self.publication_chunks.get(client)?;
        let operation = Uuid::parse_str(id).ok()?;
        let receipt = chunks.get(&operation)?;
        if operation.to_string() != id {
            return None;
        }
        Some(Operation {
            signature: receipt.signature.to_string(),
            proposal_id: None,
            profile_id: None,
            state: State::Terminal(Completed, acknowledgement(id, receipt.received)),
            lane: Lane::Regular,
        })
    }
}

#[cfg(test)]
#[path = "publication_tests.rs"]
mod tests;
