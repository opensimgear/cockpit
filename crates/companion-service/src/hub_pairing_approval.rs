use super::{Hub, Inner, Pending};
use crate::{ensure, publication::hash};
use serde_json::{json, Value};
use std::time::Duration;

/// Safe, passive snapshot of one exact native pending pairing request.
/// Opaque identity digests are not credentials and cannot authenticate a client.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingApproval {
    request_id: String,
    companion_id: String,
    name: String,
    kind: String,
    expires_at_ms: u64,
    native_revision: u64,
    replaces_credential: bool,
    preview_remaining_ms: u64,
    pending_identity: String,
    previous_credential_identity: Option<String>,
}
impl PairingApproval {
    pub fn request_id(&self) -> &str {
        &self.request_id
    }
    pub fn companion_id(&self) -> &str {
        &self.companion_id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn kind(&self) -> &str {
        &self.kind
    }
    pub fn expires_at_ms(&self) -> u64 {
        self.expires_at_ms
    }
    pub fn replaces_credential(&self) -> bool {
        self.replaces_credential
    }
    pub fn revision(&self) -> u64 {
        self.native_revision
    }
    pub fn remaining(&self) -> Duration {
        Duration::from_millis(self.preview_remaining_ms)
    }
}

fn pending_identity(request_id: &str, pending: &Pending) -> String {
    hash(
        serde_json::to_vec(&json!([
            request_id,
            pending.companion_id,
            pending.name,
            pending.kind,
            pending.expires,
            pending.secret_hash
        ]))
        .unwrap_or_default()
        .as_slice(),
    )
}
fn previous_identity(inner: &Inner, companion_id: &str) -> Option<String> {
    inner
        .record
        .credentials
        .iter()
        .find(|credential| credential.companion_id == companion_id)
        .map(|credential| hash(credential.token_hash.as_bytes()))
}
const CHANGED: &str = "Pairing request changed or expired; refresh the approval preview.";
fn changed() -> String {
    CHANGED.into()
}

fn validate_plan(
    inner: &Inner,
    plan: &PairingApproval,
    now: u64,
    revision: u64,
) -> Result<(), String> {
    let pending = inner.pending.get(&plan.request_id).ok_or_else(changed)?;
    ensure(pending.token.is_none(), CHANGED)?;
    ensure(
        pending.expires > now && pending.expires == plan.expires_at_ms,
        CHANGED,
    )?;
    ensure(
        pending.companion_id == plan.companion_id
            && pending.name == plan.name
            && pending.kind == plan.kind,
        CHANGED,
    )?;
    ensure(
        pending_identity(&plan.request_id, pending) == plan.pending_identity,
        CHANGED,
    )?;
    ensure(revision == plan.native_revision, CHANGED)?;
    let previous = previous_identity(inner, &plan.companion_id);
    ensure(
        previous == plan.previous_credential_identity
            && previous.is_some() == plan.replaces_credential,
        CHANGED,
    )
}

impl Hub {
    /// Observe an unapproved, unexpired request without expiring or otherwise
    /// mutating native pairing state.
    pub fn pairing_approval_preview(
        &self,
        request_id: &str,
        companion_id: &str,
    ) -> Result<PairingApproval, String> {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let now = self.now_ms().max(inner.last_now);
        let pending = inner
            .pending
            .get(request_id)
            .ok_or("Pairing request expired or missing.")?;
        ensure(
            pending.companion_id == companion_id,
            "Pairing installation mismatch.",
        )?;
        ensure(
            pending.token.is_none() && pending.expires > now,
            "Pairing request changed or expired; refresh the approval preview.",
        )?;
        let previous = previous_identity(&inner, companion_id);
        Ok(PairingApproval {
            request_id: request_id.into(),
            companion_id: companion_id.into(),
            name: pending.name.clone(),
            kind: pending.kind.clone(),
            expires_at_ms: pending.expires,
            native_revision: self
                .record_revision
                .load(std::sync::atomic::Ordering::Acquire),
            replaces_credential: previous.is_some(),
            preview_remaining_ms: pending.expires.saturating_sub(now),
            pending_identity: pending_identity(request_id, pending),
            previous_credential_identity: previous,
        })
    }

    /// Commit only the exact pairing snapshot shown to the trusted caller. The
    /// Hub lock spans SQLite writer acquisition and the final admission check.
    pub fn pairing_approve_admitted(
        &self,
        plan: &PairingApproval,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        let mut inner = self.mutation();
        let now = self.now_ms().max(inner.last_now);
        let current_revision = self
            .record_revision
            .load(std::sync::atomic::Ordering::Acquire);
        validate_plan(&inner, plan, now, current_revision)?;
        let expiry = plan.expires_at_ms;
        let expected_revision = plan.native_revision.saturating_add(1);
        let validated_now = now;
        self.approve_pending_admitted(
            &mut inner,
            &plan.request_id,
            Some(&plan.companion_id),
            || {
                ensure(self.now_ms().max(validated_now) < expiry, CHANGED)?;
                ensure(
                    self.record_revision
                        .load(std::sync::atomic::Ordering::Acquire)
                        == expected_revision,
                    CHANGED,
                )?;
                admit()
            },
        )
    }
}
