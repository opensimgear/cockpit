//! Bind an external Save to the exact access changes the operator reviewed.
use super::*;

#[derive(Clone, PartialEq, Eq)]
pub struct CompanionSelectionApproval {
    pub panel_id: String,
    pub revision: u64,
    pub summary: String,
    host_token: String,
    publication_hash: String,
    requested: BTreeSet<String>,
    sessions: Vec<Value>,
}

impl Hub {
    fn selection_review(
        &self,
        inner: &Inner,
        publication: &Publication,
        selection: &Value,
    ) -> Result<Option<CompanionSelectionApproval>, String> {
        let (current, desired, profile_owned) = self.selection_targets(inner, publication, selection)?;
        // A directly published head never gains or loses a profile-owned target.
        let prior = current.iter().map(|a| a.companion_id.clone()).collect::<BTreeSet<_>>();
        let changed = prior.symmetric_difference(&desired)
            .filter(|id| !profile_owned.contains(*id)).collect::<Vec<_>>();
        if changed.is_empty() {
            return Ok(None);
        }
        let mut summary = format!("Panel {}\nPublication {}", publication.ui_id, publication.publication_hash);
        for id in changed {
            if prior.contains(id) {
                summary.push_str(&format!("\nRemove access for {id}"));
            } else {
                let mut existing = inner.record.instances.iter().filter(|a| a.companion_id == *id);
                if let Some(old) = existing.next() {
                    ensure(existing.next().is_none(), "This companion has multiple controller assignments. Disconnect its extra assignments before assigning a panel.")?;
                    summary.push_str(&format!("\nReplace {} on {id} (instance {})", old.publication_hash, old.instance_id));
                } else {
                    summary.push_str(&format!("\nGrant access to {id}"));
                }
            }
        }
        let sessions = inner.sessions.iter()
            .filter(|(_, s)| !profile_owned.contains(&s.companion_id)
                && (prior.contains(&s.companion_id) || desired.contains(&s.companion_id)))
            .map(|(id, s)| json!([id, s.connection, s.transport, s.client_id, s.companion_id,
                s.token, s.armed, s.baseline_pending, s.exhausted])).collect();
        Ok(Some(CompanionSelectionApproval {
            panel_id: publication.ui_id.clone(),
            revision: self.record_revision.load(std::sync::atomic::Ordering::Acquire),
            summary,
            host_token: self.snapshot_token(),
            publication_hash: publication.publication_hash.clone(),
            requested: desired,
            sessions,
        }))
    }

    pub fn publication_selection_preview(
        &self,
        upload: PublicationUpload,
        selection: &Value,
    ) -> Result<Option<CompanionSelectionApproval>, String> {
        let publication = Publication::validate(upload)?;
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        self.selection_review(&inner, &publication, selection)
    }

    pub fn publish_external_selection(
        &self,
        upload: PublicationUpload,
        selection: &Value,
        proof: Option<&CompanionSelectionApproval>,
        authorize: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        let publication = Publication::validate(upload)?;
        let mut inner = self.mutation();
        let now = self.now_ms().max(inner.last_now);
        self.expire(&mut inner, now)?;
        let expected = self.selection_review(&inner, &publication, selection)?;
        ensure(expected.as_ref() == proof, if proof.is_some() {
            "Companion selection changed. Review it again."
        } else {
            "MCP companion assignment changes require desktop approval."
        })?;
        authorize()?;
        // Check before source callbacks and again under the persistence writer.
        let result = self.publish_selection_admitted(&mut inner, publication, selection, &mut || authorize());
        drop(inner);
        if result.is_ok() {
            self.notify_presence();
        }
        result
    }
}
