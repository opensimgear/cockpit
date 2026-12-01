use super::approval_journal::Phase;
use super::MAX_OPERATION_REPLY;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeSet;

const MAX_SELECTED_IDS_BYTES: usize = MAX_OPERATION_REPLY - 8 * 1024;

/// Durable cleanup progress contains only exact target identities and bounded outcomes.
/// Two-character state codes keep the serialized reservation fixed during transitions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Checkpoint {
    ids: Vec<String>,
    states: Vec<TargetOutcome>,
    cancellation_requested: u8,
}

impl Checkpoint {
    pub(super) fn new(ids: Vec<String>) -> Self {
        let states = vec![TargetOutcome::Pending; ids.len()];
        Self {
            ids,
            states,
            cancellation_requested: 0,
        }
    }

    pub(super) fn validate(&self) -> Result<(), String> {
        if self.ids.is_empty()
            || self.ids.len() > 64
            || self.ids.len() != self.states.len()
            || self.cancellation_requested > 1
        {
            return Err("Invalid cleanup checkpoint target count.".into());
        }
        if serde_json::to_string(&self.ids)
            .map_or(true, |encoded| encoded.len() > MAX_SELECTED_IDS_BYTES)
        {
            return Err("Oversized cleanup checkpoint identities.".into());
        }
        let mut unique = BTreeSet::new();
        for id in &self.ids {
            if id.len() > 530 || !valid_cleanup_id(id) || !unique.insert(id) {
                return Err("Invalid cleanup checkpoint identity.".into());
            }
        }
        let mut in_flight_seen = false;
        let mut pending_seen = false;
        for state in &self.states {
            match state {
                TargetOutcome::Pending => pending_seen = true,
                TargetOutcome::InFlight => {
                    if in_flight_seen || pending_seen {
                        return Err("Invalid cleanup checkpoint execution order.".into());
                    }
                    in_flight_seen = true;
                }
                outcome if outcome.is_settled() => {
                    if in_flight_seen || pending_seen {
                        return Err("Invalid cleanup checkpoint execution order.".into());
                    }
                }
                _ => return Err("Invalid cleanup checkpoint execution state.".into()),
            }
        }
        Ok(())
    }

    pub(super) fn begin(&mut self, index: usize) -> Result<(), String> {
        self.validate()?;
        if self.states.get(index) != Some(&TargetOutcome::Pending)
            || self.states[..index].iter().any(|state| !state.is_settled())
        {
            return Err("Cleanup checkpoint target cannot begin out of order.".into());
        }
        self.states[index] = TargetOutcome::InFlight;
        self.validate()
    }

    pub(super) fn settle(&mut self, index: usize, outcome: TargetOutcome) -> Result<(), String> {
        self.validate()?;
        if !outcome.is_settled() || self.states.get(index) != Some(&TargetOutcome::InFlight) {
            return Err("Cleanup checkpoint target is not in flight.".into());
        }
        self.states[index] = outcome;
        if outcome == TargetOutcome::Cancelled {
            self.finish(true);
        }
        self.validate()
    }

    pub(super) fn finish(&mut self, cancellation_requested: bool) {
        self.cancellation_requested = u8::from(cancellation_requested);
    }

    pub(super) fn finished_phase(&self) -> Phase {
        if self.states.iter().any(|state| state.is_uncertain()) {
            Phase::Uncertain
        } else if self.cancellation_requested != 0
            && (self.states.contains(&TargetOutcome::Pending)
                || self.states.contains(&TargetOutcome::Cancelled))
        {
            Phase::Cancelled
        } else if self.states.iter().all(|state| state.is_stale()) {
            Phase::Stale
        } else if self.states.contains(&TargetOutcome::Removed) {
            Phase::Completed
        } else {
            Phase::Failed
        }
    }

    pub(super) fn recovered_phase(&self, phase: Phase) -> Phase {
        if phase == Phase::Executing && self.states.iter().all(|state| state.is_settled()) {
            self.finished_phase()
        } else {
            phase
        }
    }

    pub(super) fn result(&self, phase: Phase) -> Option<Value> {
        if !matches!(
            phase,
            Phase::Executing
                | Phase::Uncertain
                | Phase::Completed
                | Phase::Stale
                | Phase::Failed
                | Phase::Cancelled
                | Phase::Expired
        ) || self.validate().is_err()
        {
            return None;
        }

        if phase == Phase::Cancelled
            && self.cancellation_requested == 0
            && self
                .states
                .iter()
                .all(|state| *state == TargetOutcome::Pending)
        {
            return None;
        }
        let mut receipts = Vec::with_capacity(self.ids.len());
        let mut removed = 0usize;
        let mut stale = 0usize;
        let mut uncertain = false;
        for (id, state) in self.ids.iter().zip(&self.states) {
            let outcome = match state {
                TargetOutcome::InFlight => TargetOutcome::Uncertain,
                TargetOutcome::Pending if self.cancellation_requested != 0 => {
                    TargetOutcome::Cancelled
                }
                TargetOutcome::Pending => TargetOutcome::NotStarted,
                settled => *settled,
            };
            removed += usize::from(outcome.is_removed());
            stale += usize::from(outcome.is_stale());
            uncertain |= outcome.is_uncertain();
            receipts.push(outcome.receipt(id));
        }
        let data = json!({
            "selectedCount": self.ids.len(),
            "receipts": receipts,
            "cancellationRequested": self.cancellation_requested != 0,
            "removedCount": removed,
        });
        let mut reply = match phase {
            Phase::Executing | Phase::Uncertain if uncertain => super::failure(
                "outcome_uncertain",
                "Inspect the uncertain cleanup targets before retrying.",
                false,
            ),
            Phase::Executing | Phase::Uncertain => super::failure(
                "outcome_uncertain",
                "Cleanup stopped before its final result could be saved. Check the target receipts before retrying.",
                false,
            ),
            Phase::Cancelled => super::failure(
                "approval_cancelled",
                "Cleanup stopped. Targets already removed stay removed.",
                false,
            ),
            Phase::Stale if stale == self.ids.len() => super::failure(
                "revision_conflict", "All selected targets changed. Review cleanup again.", false),
            Phase::Stale => super::failure(
                "approval_stale", "The original approval authority was retired. Inspect the native target.", false),
            Phase::Expired => super::failure(
                "approval_expired",
                "The original approval expired.",
                false,
            ),
            Phase::Completed | Phase::Failed if uncertain => super::failure(
                "outcome_uncertain",
                "Inspect the uncertain cleanup targets before retrying.",
                false,
            ),
            Phase::Failed => super::failure(
                "native_rejected",
                "Cockpit could not remove any selected target.",
                false,
            ),
            Phase::Completed => json!({"ok":true}),
            Phase::Awaiting | Phase::Rejected => return None,
        };
        reply["data"] = data;
        Some(reply)
    }
}

#[cfg(test)]
#[test]
fn cleanup_checkpoint_capacity_is_reserved_before_any_target_starts() {
    let mut checkpoint =
        Checkpoint::new(vec!["remembered:first".into(), "remembered:second".into()]);
    let size = |checkpoint: &Checkpoint| serde_json::to_vec(checkpoint).unwrap().len();
    let reserved = size(&checkpoint);
    assert!(checkpoint.begin(1).is_err());
    checkpoint.begin(0).unwrap();
    assert_eq!(size(&checkpoint), reserved);
    assert!(checkpoint.begin(1).is_err());
    checkpoint
        .settle(0, TargetOutcome::StaleOwnershipConflict)
        .unwrap();
    checkpoint.begin(1).unwrap();
    checkpoint.settle(1, TargetOutcome::Removed).unwrap();
    checkpoint.finish(true);
    assert_eq!(size(&checkpoint), reserved);
    assert_eq!(checkpoint.finished_phase(), Phase::Completed);
    assert!(Checkpoint::new(vec!["remembered:".into()])
        .validate()
        .is_err());
    assert!(Checkpoint::new(vec!["remembered:duplicate".into(); 2])
        .validate()
        .is_err());
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum TargetOutcome {
    #[serde(rename = "00")]
    Pending,
    #[serde(rename = "01")]
    InFlight,
    #[serde(rename = "02")]
    Removed,
    #[serde(rename = "03")]
    StaleAccessDenied,
    #[serde(rename = "04")]
    StaleResourceChanged,
    #[serde(rename = "05")]
    StaleOwnershipConflict,
    #[serde(rename = "06")]
    StaleRevisionConflict,
    #[serde(rename = "07")]
    StaleNotFound,
    #[serde(rename = "08")]
    StaleExpired,
    #[serde(rename = "09")]
    Uncertain,
    #[serde(rename = "10")]
    FailedNativeRejected,
    #[serde(rename = "11")]
    Cancelled,
    #[serde(rename = "12")]
    NotStarted,
    #[serde(rename = "13")]
    FailedReadOnly,
    #[serde(rename = "14")]
    FailedCancelled,
    #[serde(rename = "15")]
    FailedInvalidArguments,
}

impl TargetOutcome {
    pub(super) fn from_error_code(code: &str) -> Self {
        match code {
            "access_denied" => Self::StaleAccessDenied,
            "resource_changed" => Self::StaleResourceChanged,
            "ownership_conflict" => Self::StaleOwnershipConflict,
            "revision_conflict" => Self::StaleRevisionConflict,
            "not_found" => Self::StaleNotFound,
            "expired" => Self::StaleExpired,
            "outcome_uncertain" => Self::Uncertain,
            "read_only" => Self::FailedReadOnly,
            "cancelled" => Self::FailedCancelled,
            "invalid_arguments" => Self::FailedInvalidArguments,
            // Unknown native codes are deliberately reduced to the safe public code.
            _ => Self::FailedNativeRejected,
        }
    }

    pub(super) fn receipt(self, id: &str) -> Value {
        let (state, code) = match self {
            Self::Pending | Self::NotStarted => ("not-started", None),
            Self::InFlight | Self::Uncertain => ("uncertain", Some("outcome_uncertain")),
            Self::Removed => ("removed", None),
            Self::Cancelled => ("cancelled", None),
            Self::StaleAccessDenied => ("stale", Some("access_denied")),
            Self::StaleResourceChanged => ("stale", Some("resource_changed")),
            Self::StaleOwnershipConflict => ("stale", Some("ownership_conflict")),
            Self::StaleRevisionConflict => ("stale", Some("revision_conflict")),
            Self::StaleNotFound => ("stale", Some("not_found")),
            Self::StaleExpired => ("stale", Some("expired")),
            Self::FailedNativeRejected => ("failed", Some("native_rejected")),
            Self::FailedReadOnly => ("failed", Some("read_only")),
            Self::FailedCancelled => ("failed", Some("cancelled")),
            Self::FailedInvalidArguments => ("failed", Some("invalid_arguments")),
        };
        let mut receipt = json!({"id": id, "state": state});
        if let Some(code) = code {
            receipt["code"] = json!(code);
        }
        receipt
    }

    pub(super) fn is_removed(self) -> bool {
        self == Self::Removed
    }

    pub(super) fn is_stale(self) -> bool {
        matches!(
            self,
            Self::StaleAccessDenied
                | Self::StaleResourceChanged
                | Self::StaleOwnershipConflict
                | Self::StaleRevisionConflict
                | Self::StaleNotFound
                | Self::StaleExpired
        )
    }

    pub(super) fn is_uncertain(self) -> bool {
        matches!(self, Self::Uncertain | Self::InFlight)
    }

    fn is_settled(self) -> bool {
        !matches!(self, Self::Pending | Self::InFlight | Self::NotStarted)
    }
}

fn valid_cleanup_id(id: &str) -> bool {
    if id.chars().any(char::is_control) {
        return false;
    }
    let Some((family, identity)) = id.split_once(':') else {
        return false;
    };
    match family {
        "controller" => super::canonical_uuid(identity),
        "companion" => {
            crate::protocol::identifier(identity, 1, 64)
                && identity.as_bytes()[0].is_ascii_alphanumeric()
        }
        "gateway-module" => {
            let Some((gateway, module)) = identity.split_once('/') else {
                return false;
            };
            super::controller_lifecycle::canonical_gateway_id(gateway, true)
                && super::controller_lifecycle::canonical_module_id(module)
        }
        "remembered" => !identity.is_empty() && identity.len() <= 512,
        _ => false,
    }
}
