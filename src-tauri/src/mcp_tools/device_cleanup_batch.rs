use super::{
    approval_journal::{CleanupChange, Phase},
    cleanup_checkpoint::{Checkpoint, TargetOutcome},
    *,
};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Batch {
    entries: Vec<Value>,
    expected_owner: Value,
    cancel_requested: AtomicBool,
    receipts: Mutex<Vec<Value>>,
}

#[cfg(test)]
#[test]
fn cleanup_delegation_requires_known_non_access_targets() {
    let delegates = |entries| Batch::new(entries, Value::Null).permits_automatic_approval();
    let target = |kind: &str| json!({"target":{"kind":kind}});
    let ordinary = vec![target("controller"), target("gateway-module"), target("remembered")];
    assert!(delegates(ordinary.clone()));
    assert!(!delegates(vec![]));
    for protected in [target("companion"), target("unknown"), json!({})] {
        let mut mixed = ordinary.clone();
        mixed.push(protected);
        assert!(!delegates(mixed));
    }
}

#[cfg(test)]
#[test]
fn checkpoint_storage_failure_stops_native_dispatch_at_the_exact_boundary() {
    for lost_before in [true, false] {
        let batch = Batch::new(
            vec![
                json!({"id":"remembered:first"}),
                json!({"id":"remembered:second"}),
            ],
            Value::Null,
        );
        let mut calls = vec![];
        let result = batch.run_checkpointed(
            |entry, _| {
                calls.push(entry["id"].clone());
                Ok(Value::Null)
            },
            |change| match (change, lost_before) {
                (CleanupChange::Begin(0), true) | (CleanupChange::Settle(0, _), false) => {
                    Err(super::durable_approval::store_unavailable())
                }
                _ => Ok(()),
            },
        );
        assert_eq!(result["error"]["code"], "outcome_uncertain");
        assert_eq!(result["data"]["receipts"][1]["state"], "not-started");
        assert_eq!(calls.len(), usize::from(!lost_before));
        assert_eq!(
            result["data"]["receipts"][0]["state"],
            if lost_before {
                "not-started"
            } else {
                "removed"
            }
        );
    }
}

impl Batch {
    pub(super) fn new(entries: Vec<Value>, expected_owner: Value) -> Self {
        Self {
            entries,
            expected_owner,
            cancel_requested: AtomicBool::new(false),
            receipts: Mutex::default(),
        }
    }

    /// Only delegate known non-access removals. A companion removal revokes
    /// trust, even if the same batch also removes ordinary history.
    pub(super) fn permits_automatic_approval(&self) -> bool {
        !self.entries.is_empty() && self.entries.iter().all(|entry| {
            matches!(
                entry["target"]["kind"].as_str(),
                Some("controller" | "remembered" | "gateway-module")
            )
        })
    }

    pub(super) fn checkpoint(&self) -> Checkpoint {
        Checkpoint::new(
            self.entries
                .iter()
                .map(|entry| entry["id"].as_str().expect("reviewed target ID").into())
                .collect(),
        )
    }

    pub(super) fn cancel(&self) {
        self.cancel_requested.store(true, Ordering::Release);
    }

    pub(super) fn progress(&self) -> Value {
        let receipts = self.receipts.lock().unwrap_or_else(|p| p.into_inner());
        json!({"selectedCount":self.entries.len(),"receipts":*receipts,
            "cancellationRequested":self.cancel_requested.load(Ordering::Acquire)})
    }

    pub(super) fn run_checkpointed(
        &self,
        mut execute: impl FnMut(&Value, &Value) -> Result<Value, Value>,
        mut save: impl FnMut(CleanupChange) -> Result<(), Value>,
    ) -> Value {
        let mut checkpoint = self.checkpoint();
        let mut store_failed = false;
        for (index, entry) in self.entries.iter().enumerate() {
            let id = entry["id"].as_str().expect("reviewed target ID");
            let outcome = if store_failed {
                TargetOutcome::NotStarted
            } else if self.cancel_requested.load(Ordering::Acquire) {
                TargetOutcome::Cancelled
            } else if save(CleanupChange::Begin(index)).is_err() {
                store_failed = true;
                TargetOutcome::NotStarted
            } else {
                checkpoint.begin(index).expect("ordered cleanup execution");
                let outcome = if self.cancel_requested.load(Ordering::Acquire) {
                    TargetOutcome::Cancelled
                } else {
                    match execute(entry, &self.expected_owner) {
                        Ok(_) => TargetOutcome::Removed,
                        Err(error) => TargetOutcome::from_error_code(
                            error["error"]["code"].as_str().unwrap_or_default(),
                        ),
                    }
                };
                checkpoint
                    .settle(index, outcome)
                    .expect("settled cleanup outcome");
                // A failed post-write checkpoint leaves the durable in-flight marker.
                // Keep the known local receipt, but start no further target.
                store_failed = save(CleanupChange::Settle(index, outcome)).is_err();
                outcome
            };
            self.receipts
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(outcome.receipt(id));
        }
        checkpoint.finish(self.cancel_requested.load(Ordering::Acquire));
        let phase = if store_failed {
            Phase::Uncertain
        } else {
            checkpoint.finished_phase()
        };
        checkpoint.result(phase).expect("valid cleanup result")
    }

    #[cfg(test)]
    pub(super) fn run(&self, execute: impl FnMut(&Value, &Value) -> Result<Value, Value>) -> Value {
        self.run_checkpointed(execute, |_| Ok(()))
    }
}
