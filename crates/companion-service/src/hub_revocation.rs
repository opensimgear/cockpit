//! Passive revocation snapshots and a persistence-first trusted approval path.
use super::*;
use std::sync::atomic::Ordering;

const CHANGED: &str = "Companion revocation changed; refresh the approval preview.";

/// Opaque, credential-free authority for the exact revocation shown locally.
/// Private digests bind credentials and runtime identities without exposing them.
#[derive(Clone, PartialEq, Eq)]
pub struct CompanionRevocation {
    companion_id: String,
    name: String,
    assignment_count: usize,
    revision: u64,
    host_token: String,
    credential_identity: String,
    assignment_identity: String,
    effect_identity: String,
    offline: bool,
}
impl CompanionRevocation {
    pub fn companion_id(&self) -> &str {
        &self.companion_id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    pub fn assignment_count(&self) -> usize {
        self.assignment_count
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn is_offline(&self) -> bool {
        self.offline
    }
}

fn identity(value: &impl Serialize) -> Result<String, String> {
    // Temporary serialization can contain credential hashes; never retain or
    // expose it as preview metadata.
    let bytes =
        Zeroizing::new(serde_json::to_vec(value).map_err(|_| "Cannot capture companion revocation.")?);
    Ok(hash(&bytes))
}

fn capture(
    inner: &Inner,
    companion: &str,
    token: String,
    revision: u64,
) -> Result<CompanionRevocation, String> {
    let credential = inner
        .record
        .credentials
        .iter()
        .find(|item| item.companion_id == companion)
        .ok_or("Unknown companion.")?;
    let assignments = inner
        .record
        .instances
        .iter()
        .filter(|item| item.companion_id == companion)
        .collect::<Vec<_>>();
    // Bind effects whose identities or authority can change independently of
    // durable assignments. Heartbeat/input progress does not change the set of
    // sessions revoked; reconnects, arm transitions and pairing changes do.
    let sessions = inner
        .sessions
        .iter()
        .filter(|(_, item)| item.companion_id == companion)
        .map(|(id, item)| {
            json!([
                id,
                item.connection,
                item.transport,
                item.client_id,
                item.token,
                item.armed,
                item.baseline_pending,
                item.exhausted
            ])
        })
        .collect::<Vec<_>>();
    let connections = inner
        .connections
        .iter()
        .filter(|(_, owner)| owner.as_str() == companion)
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let pending = inner
        .pending
        .iter()
        .filter(|(_, item)| item.companion_id == companion)
        .map(|(id, item)| {
            json!([
                id,
                item.name,
                item.kind,
                item.expires,
                item.secret_hash,
                item.token.as_ref().map(|token| hash(token.as_bytes()))
            ])
        })
        .collect::<Vec<_>>();
    let offline = sessions.is_empty() && connections.is_empty();
    Ok(CompanionRevocation {
        companion_id: companion.into(),
        name: credential.name.clone(),
        assignment_count: assignments.len(),
        revision,
        host_token: token,
        credential_identity: identity(credential)?,
        assignment_identity: identity(&assignments)?,
        effect_identity: identity(&(sessions, connections, pending))?,
        offline,
    })
}

impl Hub {
    /// Observe exact current authority without expiring sessions or pairing state.
    pub fn companion_revocation_preview(
        &self,
        companion_id: &str,
        expected_host_token: &str,
    ) -> Result<CompanionRevocation, String> {
        let inner = self.inner.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let token = self.snapshot_token();
        ensure(token == expected_host_token, CHANGED)?;
        capture(
            &inner,
            companion_id,
            token,
            self.record_revision.load(Ordering::Acquire),
        )
    }

    /// Persist the exact approved removal before any device/session callback.
    /// The lock spans writer acquisition, final admission and postcommit cleanup.
    pub fn companion_revoke_admitted(
        &self,
        plan: &CompanionRevocation,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        self.companion_revoke_admitted_with_snapshot(plan, admit)
            .map(|(receipt, _)| receipt)
    }

    /// Return the exact successor token from the commit, before another host
    /// mutation can change the record revision.
    pub fn companion_revoke_admitted_with_snapshot(
        &self,
        plan: &CompanionRevocation,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<(Value, String), String> {
        let mut inner = self.mutation();
        let revision = self.record_revision.load(Ordering::Acquire);
        ensure(self.snapshot_token() == plan.host_token, CHANGED)?;
        ensure(
            capture(&inner, &plan.companion_id, plan.host_token.clone(), revision)? == *plan,
            CHANGED,
        )?;
        let removed = inner
            .record
            .instances
            .iter()
            .filter(|item| item.companion_id == plan.companion_id)
            .cloned()
            .collect::<Vec<_>>();
        let mut record = inner.record.clone();
        record
            .credentials
            .retain(|item| item.companion_id != plan.companion_id);
        record
            .instances
            .retain(|item| item.companion_id != plan.companion_id);
        self.persist_admitted(&record, &mut || {
            ensure(
                self.record_revision.load(Ordering::Acquire) == revision.saturating_add(1),
                CHANGED,
            )?;
            admit()
        })?;
        // From here revocation is durable, including when a callback fails.
        let mut errors = self.finish_revocation(&mut inner, record, &plan.companion_id);
        for item in removed {
            if let Err(error) = self.sink.unregister(&item.instance_id) {
                errors.push(error);
            }
        }
        let mut result = json!({"revoked":true});
        if !errors.is_empty() {
            let diagnostic = format!(
                "Companion revocation committed. Source cleanup needs attention: {}",
                errors.join("; ")
            );
            inner.diagnostic = Some(diagnostic.clone());
            result["cleanupDiagnostic"] = json!(diagnostic);
        }
        let successor = self.snapshot_token();
        drop(inner);
        self.notify_presence();
        self.notify_panel_operations();
        Ok((result, successor))
    }

    /// Common postcommit teardown. Existing manual/wire callers retain their
    /// descriptor compensation behavior before reaching this boundary.
    pub(super) fn finish_revocation(
        &self,
        inner: &mut Inner,
        record: Record,
        companion: &str,
    ) -> Vec<String> {
        // Publish the durable credential and retire authentication before
        // invoking source callbacks, which can fail after commit.
        inner.record = record;
        inner.connections.retain(|_, owner| owner != companion);
        let connected = inner.connections.keys().cloned().collect::<BTreeSet<_>>();
        inner
            .display_reports
            .retain(|connection, _| connected.contains(connection));
        inner
            .render_profiles
            .retain(|connection, _| connected.contains(connection));
        let pending = inner
            .pending
            .iter()
            .filter(|(_, item)| item.companion_id == companion)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in pending {
            Self::notify_pairing(inner, &id, Some("Pairing approval was revoked."));
            inner.pending.remove(&id);
        }
        let sessions = inner
            .sessions
            .iter()
            .filter(|(_, item)| item.companion_id == companion)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        let errors = sessions
            .into_iter()
            .filter_map(|id| self.disarm_cleanup(inner, &id, "revoked", true))
            .collect();
        let retained = inner
            .record
            .instances
            .iter()
            .map(|item| item.instance_id.clone())
            .collect::<BTreeSet<_>>();
        inner.feedback.retain(|id, _| retained.contains(id));
        errors
    }
}
