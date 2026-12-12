use super::{compact_operation_result, failure, Value, MAX_CLIENTS, MAX_OPERATIONS};
use super::approval::TargetEvidence;
use super::approval_audit::{self, Stage};
use super::approval_journal::{Phase, Record};
use osg_persistence::NewActivityEvent;
use serde_json::json;
use std::{collections::BTreeMap, time::Instant};

#[path = "operation_ledger/admission.rs"]
mod admission;
use admission::Lane;

#[path = "operation_ledger/publication.rs"]
mod publication;

#[path = "operation_ledger/assistant.rs"]
mod assistant;
pub(crate) use assistant::{OperationPhase, OperationReceipt};
use OperationPhase::*;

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
    Terminal(OperationPhase, Value),
}

struct Operation {
    signature: String,
    proposal_id: Option<String>,
    profile_id: Option<uuid::Uuid>,
    state: State,
    lane: Lane,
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

    fn retire(&mut self, state: OperationPhase, code: &'static str, message: &'static str) {
        self.state = State::Terminal(state, failure(code, message, false));
    }

    fn expire(&mut self, id: &str, now: Instant) -> Option<NewActivityEvent> {
        if matches!(&self.state, State::Approval(proposal) if now >= proposal.expires) {
            let audit = self.audit(id, Stage::Expired);
            self.retire(
                Expired,
                "approval_expired",
                "The desktop approval request expired.",
            );
            return audit;
        }
        None
    }

    fn snapshot(&self, operation: &str) -> Value {
        let result = match &self.state {
            State::Terminal(_, result) => Some(result),
            _ => None,
        };
        let mut data = json!({"operationId":operation,"state":self.phase(),"result":result});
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
        if let State::Executing(Proposal { evidence: TargetEvidence::DeviceCleanup(batch), .. }) = &self.state {
            data["cleanup"] = batch.progress();
        }
        json!({"ok":true,"data":data})
    }

    fn phase(&self) -> OperationPhase {
        match self.state {
            State::Pending => Pending,
            State::Approval(_) => AwaitingApproval,
            State::Executing(_) => Executing,
            State::Terminal(phase, _) => phase,
        }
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
    publication_chunks: BTreeMap<String, publication::Receipts>,
    assistant: assistant::Runs,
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
            let phase = record.cleanup.as_ref().map_or(record.phase, |cleanup| cleanup.recovered_phase(record.phase));
            let (state, result) = match phase {
                Phase::Awaiting | Phase::Stale => (Stale, failure("approval_stale", "The original approval authority was retired. Inspect the native target.", false)),
                Phase::Executing | Phase::Uncertain => (Uncertain, failure("outcome_uncertain", "Inspect the current native target to reconcile this operation.", false)),
                Phase::Completed => (Completed, json!({"ok":true,"data":{"state":"completed","reconciliation":"Cockpit retained a successful tool receipt. Read the native target for its current state."}})),
                Phase::Failed => (Failed, failure("operation_failed", "The original operation returned a failure. Inspect the native target.", false)),
                Phase::Rejected => (Rejected, failure("approval_rejected", "The original approval was rejected.", false)),
                Phase::Cancelled => (Cancelled, failure("approval_cancelled", "The original operation was cancelled. Read the native target to reconcile any committed changes.", false)),
                Phase::Expired => (Expired, failure("approval_expired", "The original approval expired.", false)),
            };
            let mut result = record.cleanup.as_ref().and_then(|cleanup| cleanup.result(phase)).unwrap_or(result);
            result["operationId"] = json!(record.operation);
            self.recovered.entry(record.client.clone()).or_default().insert(record.operation.clone(), Operation {
                signature: record.signature.clone(),
                proposal_id: Some(record.proposal.clone()),
                profile_id: None,
                state: State::Terminal(state, result),
                lane: Lane::Regular,
            });
        }
    }

    fn recovered(&self, client: &str, id: &str) -> Option<&Operation> {
        self.recovered.get(client)?.get(id)
    }

    fn entry(&mut self, client: &str, id: &str) -> Option<&mut Operation> {
        let entry = if assistant_client(client) {
            self.assistant.active(client)?.operations.get_mut(id)?
        } else {
            self.clients.get_mut(client)?.get_mut(id)?
        };
        self.audit.extend(entry.expire(id, Instant::now()));
        Some(entry)
    }

    fn completion_entry(&mut self, client: &str, id: &str) -> Option<(&mut Operation, bool)> {
        if !assistant_client(client) {
            return self.entry(client, id).map(|entry| (entry, true));
        }
        let (entry, active) = self.assistant.completion(client, id)?;
        if active {
            self.audit.extend(entry.expire(id, Instant::now()));
        }
        Some((entry, active))
    }

    pub(super) fn start_assistant_run(&mut self, client: &str) {
        self.assistant.start(client);
    }

    pub(super) fn retire_assistant_run(&mut self, client: &str, cancelled: bool) {
        let Some(mut run) = self.assistant.take_active(client) else { return; };
        run.cancelled = cancelled;
        if let Some(chunks) = self.publication_chunks.remove(client) {
            run.completed_chunks = chunks.into_keys().collect();
        }
        for (id, entry) in &mut run.operations {
            self.audit.extend(entry.expire(id, Instant::now()));
            if matches!(entry.state, State::Approval(_)) {
                let (phase, stage) = if cancelled {
                    (Cancelled, Stage::Cancelled)
                } else {
                    (Stale, Stage::Stale)
                };
                self.audit.extend(entry.audit(id, stage));
                entry.state = State::Terminal(phase, Value::Null);
            }
        }
        self.assistant.remember(run);
    }

    pub(super) fn take_audit(&mut self) -> Vec<NewActivityEvent> {
        std::mem::take(&mut self.audit)
    }

    pub(super) fn expired_proposal(&mut self, client: &str, operation: &str) -> Option<String> {
        let entry = if let Some((entry, _)) = self.completion_entry(client, operation) {
            entry
        } else {
            self.recovered(client, operation)?
        };
        matches!(entry.state, State::Terminal(Expired, _)).then(|| entry.proposal_id.clone()).flatten()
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
        if let Some(entry) = self.completed_chunk(client, id) {
            return replay_operation(&entry, id, signature).map(Some);
        }
        let Some(entry) = self.entry(client, id) else {
            return Ok(None);
        };
        replay_operation(entry, id, signature).map(Some)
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
            Admission::Fresh => self.publish_approval(client, id, proposal).map(|reply| (reply, true)),
        }
    }

    pub(super) fn publish_approval(&mut self, client: &str, id: &str, proposal: Proposal) -> Result<Value, Value> {
        if let Some(run) = self.assistant.retired(client) {
            if let Some(entry) = run.operations.get_mut(id).filter(|entry| matches!(entry.state, State::Pending)) {
                entry.state = State::Terminal(if run.cancelled { Cancelled } else { Stale }, Value::Null);
            }
            return Err(retired_run());
        }
        let Some(entry) = self.entry(client, id).filter(|entry| matches!(entry.state, State::Pending)) else {
            return if assistant_client(client) { Err(retired_run()) } else { Err(unknown()) };
        };
        entry.proposal_id = Some(proposal.id.clone());
        entry.state = State::Approval(proposal);
        let audit = entry.audit(id, Stage::Proposed);
        let reply = entry.snapshot(id);
        self.audit.extend(audit);
        Ok(reply)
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
                Rejected,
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
            return self.retained_snapshot(client, id);
        };
        let audit = if matches!(entry.state, State::Approval(_)) {
            let audit = entry.audit(id, Stage::Cancelled);
            entry.retire(
                Cancelled,
                "approval_cancelled",
                "This operation was cancelled before approval.",
            );
            audit
        } else {
            if let State::Executing(Proposal { evidence: TargetEvidence::DeviceCleanup(batch), .. }) = &entry.state {
                batch.cancel();
            }
            None
        };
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
                entry.retire(Rejected, "approval_busy", "A desktop approval dialog is already open. Submit a new operationId after it closes.");
            } else {
                entry.retire(
                    Stale,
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

    pub(super) fn approval_pending(&mut self, client: &str, operation: &str, proposal: &str) -> bool {
        self.entry(client, operation).is_some_and(|entry| {
            matches!(&entry.state, State::Approval(current) if current.id == proposal)
        })
    }

    pub(super) fn retire_approvals(&mut self, client: &str) {
        if let Some(entries) = self.clients.get_mut(client) {
            for (id, entry) in entries {
                self.audit.extend(entry.expire(id, Instant::now()));
                if matches!(entry.state, State::Approval(_)) {
                    self.audit.extend(entry.audit(id, Stage::Stale));
                    entry.retire(
                        Stale,
                        "approval_stale",
                        "The requesting credential or listener changed.",
                    );
                }
            }
        }
    }

    pub(super) fn retire_for_restore(&mut self) {
        for (id, entry) in self.clients.values_mut().chain(self.assistant.active_operations()).flat_map(|operations| operations.iter_mut()) {
            self.audit.extend(entry.expire(id, Instant::now()));
            if matches!(&entry.state, State::Approval(proposal)
                if !matches!(&proposal.evidence, TargetEvidence::StorageRestart(_)))
            {
                self.audit.extend(entry.audit(id, Stage::Stale));
                entry.retire(Stale, "approval_stale", "A backup restore was queued. Restart Cockpit and request a new approval.");
            }
        }
    }

    pub(super) fn finish(&mut self, client: &str, id: &str, tool: &str, result: &Value) {
        if tool == "companion_publish_chunk" && self.retain_completed_chunk(client, id, result) {
            return;
        }
        if let Some((entry, retain_result)) = self.completion_entry(client, id) {
            if !matches!(entry.state, State::Pending) {
                return;
            }
            let state = match result["error"]["code"].as_str() {
                _ if result["ok"] == true => Completed,
                Some("draft_expired") => Expired,
                Some("outcome_uncertain") => Uncertain,
                _ => Failed,
            };
            if state == Completed && assistant_client(client) {
                entry.profile_id = assistant::saved_profile_id(tool, result);
            }
            entry.state = State::Terminal(state, retained_result(result, id, retain_result));
        }
    }

    pub(super) fn interrupt(&mut self, client: &str, id: &str) -> Value {
        let mut result = failure(
            "outcome_uncertain",
            "Native work stopped before confirming its outcome. Inspect the current native target before issuing another write.",
            false,
        );
        result["operationId"] = json!(id);
        if let Some((entry, retain_result)) = self.completion_entry(client, id) {
            if matches!(entry.state, State::Pending | State::Executing(_)) {
                let audit = entry.audit(id, Stage::Uncertain);
                entry.state = State::Terminal(Uncertain, retained_result(&result, id, retain_result));
                self.audit.extend(audit);
            }
        }
        result
    }

    pub(super) fn finish_approval(&mut self, client: &str, id: &str, result: &Value) {
        if let Some((entry, retain_result)) = self.completion_entry(client, id) {
            if !matches!(entry.state, State::Executing(_)) {
                return;
            }
            let (state, stage) = match approval_outcome(result) {
                Phase::Completed => (Completed, Stage::Completed),
                Phase::Stale => (Stale, Stage::Stale),
                Phase::Expired => (Expired, Stage::Expired),
                Phase::Uncertain => (Uncertain, Stage::Uncertain),
                Phase::Cancelled => (Cancelled, Stage::Cancelled),
                _ => (Failed, Stage::Failed),
            };
            let audit = entry.audit(id, stage);
            entry.state = State::Terminal(state, retained_result(result, id, retain_result));
            self.audit.extend(audit);
        }
    }

    pub(super) fn status(&mut self, client: &str, id: &str) -> Value {
        if let Some(entry) = self.entry(client, id) {
            return entry.snapshot(id);
        }
        self.retained_snapshot(client, id)
    }

    fn retained_snapshot(&self, client: &str, id: &str) -> Value {
        self.recovered(client, id).map(|entry| entry.snapshot(id))
            .or_else(|| self.completed_chunk(client, id).map(|entry| entry.snapshot(id)))
            .unwrap_or_else(unknown)
    }
}

pub(super) fn assistant_client(client: &str) -> bool {
    client.starts_with(super::ASSISTANT_RUN_PREFIX)
}

fn retired_run() -> Value {
    failure("access_denied", "The assistant run is no longer authorized.", false)
}

fn retained_result(result: &Value, id: &str, active: bool) -> Value {
    if active { compact_operation_result(result, id) } else { Value::Null }
}

pub(super) fn approval_outcome(result: &Value) -> Phase {
    match result["error"]["code"].as_str() {
        _ if result["ok"] == true => Phase::Completed,
        Some("access_denied" | "revision_conflict" | "ownership_conflict" | "not_found") => Phase::Stale,
        Some("expired") => Phase::Expired,
        Some("outcome_uncertain") => Phase::Uncertain,
        Some("approval_cancelled") => Phase::Cancelled,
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
#[path = "operation_ledger/tests.rs"]
mod tests;
