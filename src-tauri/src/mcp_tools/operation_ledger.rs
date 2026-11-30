use super::{compact_operation_result, failure, Value, MAX_CLIENTS, MAX_OPERATIONS};
use super::approval::TargetEvidence;
use super::approval_audit::{self, Stage};
use super::approval_journal::{Phase, Record};
use osg_persistence::NewActivityEvent;
use serde_json::json;
use std::{collections::BTreeMap, time::Instant};

#[derive(Clone)]
pub(super) struct Proposal {
    pub(super) id: String,
    pub(super) target: String,
    pub(super) revision: u64,
    pub(super) evidence: TargetEvidence,
    pub(super) expires: Instant,
}

#[derive(Default)]
enum State {
    #[default]
    Pending,
    Approval(Proposal),
    Executing(Proposal),
    Terminal(&'static str, Value),
}

struct Operation {
    signature: String,
    proposal_id: Option<String>,
    state: State,
}

impl Operation {
    fn audit(&self, id: &str, stage: Stage) -> Option<NewActivityEvent> {
        match &self.state {
            State::Approval(proposal) | State::Executing(proposal) => {
                approval_audit::event(id, proposal, stage)
            }
            _ => None,
        }
    }

    fn retire(&mut self, state: &'static str, code: &'static str, message: &'static str) {
        self.state = State::Terminal(state, failure(code, message, false));
    }

    fn expire(&mut self, id: &str, now: Instant) -> Option<NewActivityEvent> {
        if matches!(&self.state, State::Approval(proposal) if now >= proposal.expires) {
            let audit = self.audit(id, Stage::Expired);
            self.retire(
                "expired",
                "approval_expired",
                "The desktop approval request expired.",
            );
            return audit;
        }
        None
    }

    fn snapshot(&self, operation: &str) -> Value {
        let (state, result) = match &self.state {
            State::Pending => ("pending", None),
            State::Approval(_) => ("awaiting-approval", None),
            State::Executing(_) => ("executing", None),
            State::Terminal(state, result) => (*state, Some(result)),
        };
        let mut data = json!({"operationId":operation,"state":state,"result":result});
        if let Some(id) = self.proposal_id.as_ref() {
            data["proposalId"] = json!(id);
        }
        if let State::Approval(Proposal { evidence: TargetEvidence::CompanionFirmwareFlash(plan), .. }) = &self.state {
            data["firmware"] = plan.preview();
        }
        if let State::Approval(Proposal { evidence: TargetEvidence::CompanionUsbForget(plan), .. }) = &self.state {
            data["usbForget"] = plan.preview();
        }
        if let State::Approval(Proposal { evidence: TargetEvidence::CompanionUsbProvision(plan), .. }) = &self.state {
            data["usbProvision"] = plan.preview();
        }
        json!({"ok":true,"data":data})
    }

    fn replay(&self, operation: &str) -> Value {
        match &self.state {
            State::Terminal(_, result) => {
                let mut reply = result.clone();
                if self.proposal_id.is_some() {
                    reply["operationId"] = json!(operation);
                }
                reply
            }
            State::Pending => json!({"ok":true,"data":{"operationId":operation,"state":"pending",
                "reconciliation":"Poll operation_status; the original request is still running."}}),
            State::Approval(_) | State::Executing(_) => self.snapshot(operation),
        }
    }
}

#[derive(Default)]
pub(super) struct Ledger {
    clients: BTreeMap<String, BTreeMap<String, Operation>>,
    recovered: BTreeMap<String, BTreeMap<String, Operation>>,
    audit: Vec<NewActivityEvent>,
}

pub(super) enum Admission {
    Fresh,
    Reply(Value),
}

impl Ledger {
    pub(super) fn recover(&mut self, records: &[Record]) {
        for record in records {
            let (state, result) = match record.phase {
                Phase::Awaiting | Phase::Stale => ("stale", failure("approval_stale", "The original approval authority was retired. Inspect the native target.", false)),
                Phase::Executing | Phase::Uncertain => ("uncertain", failure("outcome_uncertain", "Inspect the current native target to reconcile this operation.", false)),
                Phase::Completed => ("completed", json!({"ok":true,"data":{"state":"completed","reconciliation":"Cockpit retained a successful tool receipt. Read the native target for its current state."}})),
                Phase::Failed => ("failed", failure("operation_failed", "The original operation returned a failure. Inspect the native target.", false)),
                Phase::Rejected => ("rejected", failure("approval_rejected", "The original approval was rejected.", false)),
                Phase::Cancelled => ("cancelled", failure("approval_cancelled", "The original operation was cancelled before execution.", false)),
                Phase::Expired => ("expired", failure("approval_expired", "The original approval expired.", false)),
            };
            let mut result = result;
            result["operationId"] = json!(record.operation);
            self.recovered.entry(record.client.clone()).or_default().insert(record.operation.clone(), Operation {
                signature: record.signature.clone(),
                proposal_id: Some(record.proposal.clone()),
                state: State::Terminal(state, result),
            });
        }
    }

    fn recovered(&self, client: &str, id: &str) -> Option<&Operation> {
        self.recovered.get(client)?.get(id)
    }

    fn entry(&mut self, client: &str, id: &str) -> Option<&mut Operation> {
        let entry = self.clients.get_mut(client)?.get_mut(id)?;
        self.audit.extend(entry.expire(id, Instant::now()));
        Some(entry)
    }

    pub(super) fn take_audit(&mut self) -> Vec<NewActivityEvent> {
        std::mem::take(&mut self.audit)
    }

    pub(super) fn replay(
        &mut self,
        client: &str,
        id: &str,
        signature: &str,
    ) -> Result<Option<Value>, Value> {
        if let Some(entry) = self.recovered(client, id) {
            return replay_operation(entry, id, signature).map(Some);
        }
        let Some(entry) = self.entry(client, id) else {
            return Ok(None);
        };
        replay_operation(entry, id, signature).map(Some)
    }

    pub(super) fn begin(
        &mut self,
        client: &str,
        id: &str,
        signature: String,
    ) -> Result<Admission, Value> {
        if let Some(reply) = self.replay(client, id, &signature)? {
            return Ok(Admission::Reply(reply));
        }
        // Retaining UUIDs prevents a reconnect from replaying a native mutation.
        if !self.clients.contains_key(client) && self.clients.len() >= MAX_CLIENTS {
            return Err(failure("capacity", "The MCP operation client limit has been reached. Reconcile native state and restart MCP before admitting a new client.", false));
        }
        let entries = self.clients.entry(client.into()).or_default();
        if entries.len() >= MAX_OPERATIONS {
            return Err(failure("capacity", "The retained operation limit for this client has been reached. Reconcile native state before restarting MCP.", false));
        }
        entries.insert(
            id.into(),
            Operation {
                signature,
                proposal_id: None,
                state: State::Pending,
            },
        );
        Ok(Admission::Fresh)
    }

    pub(super) fn submit(
        &mut self,
        client: &str,
        id: &str,
        signature: String,
        proposal: Proposal,
    ) -> Result<(Value, bool), Value> {
        match self.begin(client, id, signature)? {
            Admission::Reply(reply) => Ok((reply, false)),
            Admission::Fresh => Ok((self.publish_approval(client, id, proposal), true)),
        }
    }

    pub(super) fn publish_approval(&mut self, client: &str, id: &str, proposal: Proposal) -> Value {
        let entry = self.entry(client, id).expect("fresh ledger reservation");
        entry.proposal_id = Some(proposal.id.clone());
        entry.state = State::Approval(proposal);
        let audit = entry.audit(id, Stage::Proposed);
        let reply = entry.snapshot(id);
        self.audit.extend(audit);
        reply
    }

    pub(super) fn decide(
        &mut self,
        client: &str,
        id: &str,
        proposal_id: &str,
        approved: bool,
    ) -> Option<Proposal> {
        let entry = self.entry(client, id)?;
        let State::Approval(proposal) = &entry.state else { return None; };
        if proposal.id != proposal_id {
            return None;
        }
        if !approved {
            let audit = entry.audit(id, Stage::Declined);
            entry.retire(
                "rejected",
                "approval_rejected",
                "The desktop declined this operation.",
            );
            self.audit.extend(audit);
            return None;
        }
        let proposal = proposal.clone();
        let audit = entry.audit(id, Stage::Approved);
        entry.state = State::Executing(proposal.clone());
        self.audit.extend(audit);
        Some(proposal)
    }

    pub(super) fn cancel(&mut self, client: &str, id: &str) -> Value {
        let Some(entry) = self.entry(client, id) else {
            return self.recovered(client, id).map_or_else(unknown, |entry| entry.snapshot(id));
        };
        let audit = if matches!(entry.state, State::Approval(_)) {
            let audit = entry.audit(id, Stage::Cancelled);
            entry.retire(
                "cancelled",
                "approval_cancelled",
                "This operation was cancelled before approval.",
            );
            audit
        } else { None };
        let reply = entry.snapshot(id);
        self.audit.extend(audit);
        reply
    }

    pub(super) fn retire_proposal(
        &mut self,
        client: &str,
        id: &str,
        proposal_id: &str,
        busy: bool,
    ) -> Value {
        let Some(entry) = self.entry(client, id) else {
            return unknown();
        };
        let audit = if matches!(&entry.state, State::Approval(proposal) if proposal.id == proposal_id) {
            let audit = entry.audit(id, if busy { Stage::Busy } else { Stage::Stale });
            if busy {
                entry.retire("rejected", "approval_busy", "A desktop approval dialog is already open. Submit a new operationId after it closes.");
            } else {
                entry.retire(
                    "stale",
                    "approval_stale",
                    "The requesting credential or listener changed.",
                );
            }
            audit
        } else { None };
        let reply = entry.replay(id);
        self.audit.extend(audit);
        reply
    }

    pub(super) fn retire_approvals(&mut self, client: &str) {
        if let Some(entries) = self.clients.get_mut(client) {
            for (id, entry) in entries {
                self.audit.extend(entry.expire(id, Instant::now()));
                if matches!(entry.state, State::Approval(_)) {
                    self.audit.extend(entry.audit(id, Stage::Stale));
                    entry.retire(
                        "stale",
                        "approval_stale",
                        "The requesting credential or listener changed.",
                    );
                }
            }
        }
    }

    pub(super) fn retire_for_restore(&mut self) {
        for (id, entry) in self.clients.values_mut().flat_map(|operations| operations.iter_mut()) {
            self.audit.extend(entry.expire(id, Instant::now()));
            if matches!(entry.state, State::Approval(_)) {
                self.audit.extend(entry.audit(id, Stage::Stale));
                entry.retire("stale", "approval_stale", "A backup restore was queued. Restart Cockpit and request a new approval.");
            }
        }
    }

    pub(super) fn finish(&mut self, client: &str, id: &str, result: &Value) {
        if let Some(entry) = self.entry(client, id) {
            if !matches!(entry.state, State::Pending) {
                return;
            }
            let state = match result["error"]["code"].as_str() {
                _ if result["ok"] == true => "completed",
                Some("draft_expired") => "expired",
                Some("outcome_uncertain") => "uncertain",
                _ => "failed",
            };
            entry.state = State::Terminal(state, compact_operation_result(result, id));
        }
    }

    pub(super) fn interrupt(&mut self, client: &str, id: &str) -> Value {
        let mut result = failure(
            "outcome_uncertain",
            "Native work stopped before confirming its outcome. Inspect the current native target before issuing another write.",
            false,
        );
        result["operationId"] = json!(id);
        if let Some(entry) = self.entry(client, id) {
            if matches!(entry.state, State::Pending | State::Executing(_)) {
                let audit = entry.audit(id, Stage::Uncertain);
                entry.state = State::Terminal("uncertain", result.clone());
                self.audit.extend(audit);
            }
        }
        result
    }

    pub(super) fn finish_approval(&mut self, client: &str, id: &str, result: &Value) {
        if let Some(entry) = self.entry(client, id) {
            if !matches!(entry.state, State::Executing(_)) {
                return;
            }
            let (state, stage) = match approval_outcome(result) {
                Phase::Completed => ("completed", Stage::Completed),
                Phase::Stale => ("stale", Stage::Stale),
                Phase::Expired => ("expired", Stage::Expired),
                Phase::Uncertain => ("uncertain", Stage::Uncertain),
                _ => ("failed", Stage::Failed),
            };
            let audit = entry.audit(id, stage);
            entry.state = State::Terminal(state, compact_operation_result(result, id));
            self.audit.extend(audit);
        }
    }

    pub(super) fn status(&mut self, client: &str, id: &str) -> Value {
        if let Some(entry) = self.entry(client, id) {
            return entry.snapshot(id);
        }
        self.recovered(client, id).map_or_else(unknown, |entry| entry.snapshot(id))
    }
}

pub(super) fn approval_outcome(result: &Value) -> Phase {
    match result["error"]["code"].as_str() {
        _ if result["ok"] == true => Phase::Completed,
        Some("access_denied" | "revision_conflict" | "ownership_conflict" | "not_found") => Phase::Stale,
        Some("expired") => Phase::Expired,
        Some("outcome_uncertain") => Phase::Uncertain,
        _ => Phase::Failed,
    }
}

fn unknown() -> Value {
    failure("operation_unknown", "This operation is not retained for this client. Inspect native state before submitting a fresh operationId.", false)
}

fn replay_operation(entry: &Operation, id: &str, signature: &str) -> Result<Value, Value> {
    if entry.signature != signature {
        return Err(failure("operation_conflict", "This operationId was already used with different arguments. Inspect operation_status and submit a new operationId.", false));
    }
    Ok(entry.replay(id))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn proposal(deadline: Instant) -> Proposal {
        Proposal {
            id: "proposal".into(),
            target: "saved".into(),
            revision: 7,
            evidence: TargetEvidence::Profile { owner: Value::Null },
            expires: deadline,
        }
    }

    #[test]
    fn proposal_expires_and_retains_identity_without_re_admission() {
        let mut ledger = Ledger::default();
        let expired = proposal(Instant::now());
        ledger
            .submit("client", "operation", "args".into(), expired.clone())
            .unwrap();
        assert_eq!(
            ledger.status("client", "operation")["data"]["state"],
            "expired"
        );
        assert!(ledger
            .decide("client", "operation", &expired.id, true)
            .is_none());
        let replay = ledger
            .submit("client", "operation", "args".into(), expired)
            .unwrap();
        assert!(!replay.1);
        assert_eq!(replay.0["error"]["code"], "approval_expired");
        assert_eq!(
            ledger.status("client", "operation")["data"]["proposalId"],
            "proposal"
        );
    }

    #[test]
    fn wrong_client_cannot_decide_and_native_consumption_is_one_use() {
        let mut ledger = Ledger::default();
        let pending = proposal(Instant::now() + Duration::from_secs(60));
        ledger
            .submit("client", "operation", "args".into(), pending)
            .unwrap();
        assert_eq!(
            ledger.cancel("other", "operation")["error"]["code"],
            "operation_unknown"
        );
        assert!(ledger
            .decide("other", "operation", "proposal", true)
            .is_none());
        assert!(ledger
            .decide("client", "operation", "proposal", true)
            .is_some());
        assert_eq!(
            ledger.cancel("client", "operation")["data"]["state"],
            "executing"
        );
        assert!(ledger
            .decide("client", "operation", "proposal", true)
            .is_none());
        ledger.finish_approval(
            "client",
            "operation",
            &failure("revision_conflict", "Target changed.", false),
        );
        assert_eq!(
            ledger.status("client", "operation")["data"]["state"],
            "stale"
        );
    }

    #[test]
    fn approval_without_a_success_receipt_finishes_as_failed() {
        let mut ledger = Ledger::default();
        let pending = proposal(Instant::now() + Duration::from_secs(60));
        ledger
            .submit("client", "operation", "args".into(), pending)
            .unwrap();
        assert!(ledger.decide("client", "operation", "proposal", true).is_some());
        let failed = failure("native_rejected", "Native work returned an error.", false);
        ledger.finish_approval("client", "operation", &failed);
        let status = ledger.status("client", "operation");
        assert_eq!(status["data"]["state"], "failed");
        assert_eq!(status["data"]["result"], failed);
        assert_eq!(status["data"]["proposalId"], "proposal");
    }
}
