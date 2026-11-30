//! Exact local approval for deleting immutable retained panel revisions.
use super::*;
use std::sync::atomic::Ordering;

const CHANGED: &str = "Companion prune changed; refresh the approval preview.";
type Hashes = BTreeSet<String>;
type Removals = BTreeMap<String, String>;

#[derive(Clone, PartialEq, Eq)]
struct Request {
    requester: String,
    host_token: String,
    retained: Hashes,
    managed: Hashes,
}

/// Opaque authority for the exact removals, heads and protected references.
#[derive(Clone, PartialEq, Eq)]
pub struct CompanionPrune {
    request: Request,
    revision: u64,
    removals: Removals,
    heads: BTreeMap<String, String>,
    publications: Removals,
    assignments: Vec<(String, String, Option<String>)>,
    sessions: BTreeMap<String, String>,
    sql_references: Hashes,
}
impl CompanionPrune {
    pub fn requester(&self) -> &str {
        &self.request.requester
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    /// Immutable publication hash to panel identity, sorted by hash.
    pub fn removals(&self) -> &BTreeMap<String, String> {
        &self.removals
    }
    pub fn removal_count(&self) -> usize {
        self.removals.len()
    }
    pub fn head_count(&self) -> usize {
        self.heads
            .values()
            .filter(|hash| self.removals.contains_key(*hash))
            .count()
    }
    pub fn summary(&self) -> String {
        let mut summary = format!(
            "Remove {} retained panel revisions and {} saved heads.",
            self.removal_count(),
            self.head_count()
        );
        for (hash, panel) in self.removals.iter().take(5) {
            // Validated panel IDs and hashes contain no control characters.
            let head = if self.heads.get(panel) == Some(hash) {
                " (saved head)"
            } else {
                ""
            };
            summary.push_str(&format!("\n{panel}: {hash}{head}"));
        }
        if self.removals.len() > 5 {
            summary.push_str(&format!(
                "\n{} additional revisions in this batch.",
                self.removals.len() - 5
            ));
        }
        summary
    }
}

pub(super) fn protected_arguments(value: &Value) -> Result<(Hashes, Hashes), String> {
    let hashes = value["hashes"]
        .as_array()
        .filter(|items| items.len() <= 100)
        .ok_or("Invalid panel retention list.")?;
    let ids = value["panelIds"]
        .as_array()
        .filter(|items| items.len() <= 128)
        .ok_or("Invalid panel identity list.")?;
    let retained = hashes
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|value| digest_id(value))
                .map(str::to_owned)
                .ok_or_else(|| "Invalid panel retention hash.".into())
        })
        .collect::<Result<Hashes, String>>()?;
    let managed = ids
        .iter()
        .map(|value| {
            value
                .as_str()
                .filter(|value| id(value))
                .map(str::to_owned)
                .ok_or_else(|| "Invalid panel identity.".into())
        })
        .collect::<Result<Hashes, String>>()?;
    Ok((retained, managed))
}
fn request(value: &Value) -> Result<Request, String> {
    exact(
        value,
        &[
            "command",
            "clientId",
            "expectedHostToken",
            "hashes",
            "panelIds",
        ],
        &[],
    )?;
    ensure(
        value["command"] == "companion_prune",
        "Invalid companion prune command.",
    )?;
    let requester = field(value, "clientId")?;
    ensure(
        !requester.is_empty()
            && requester.len() <= 256
            && requester
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
        "Invalid prune requester.",
    )?;
    let (retained, managed) = protected_arguments(value)?;
    Ok(Request {
        requester: requester.into(),
        host_token: field(value, "expectedHostToken")?.into(),
        retained,
        managed,
    })
}

impl Hub {
    pub(in crate::hub::content) fn prune_removals(
        &self,
        inner: &Inner,
        requested: &Hashes,
        managed: &Hashes,
    ) -> Result<(Removals, Hashes), String> {
        let sql = match self
            .storage
            .as_ref()
            .and_then(|storage| storage.host_snapshot_store())
        {
            Some(store) => store.retained_publications()?,
            None => Hashes::new(),
        };
        let mut retained = requested.clone();
        retained.extend(sql.iter().cloned());
        retained.extend(
            inner
                .record
                .instances
                .iter()
                .map(|a| a.publication_hash.clone()),
        );
        retained.extend(inner.record.instances.iter().filter_map(|a| {
            a.ownership
                .as_ref()
                .map(|owner| owner.baseline_publication_hash.clone())
        }));
        retained.extend(
            inner
                .sessions
                .values()
                .map(|session| session.token.publication_hash.clone()),
        );
        Ok((
            inner
                .publications
                .iter()
                .filter(|(hash, panel)| managed.contains(&panel.ui_id) && !retained.contains(*hash))
                .map(|(hash, panel)| (hash.clone(), panel.ui_id.clone()))
                .collect(),
            sql,
        ))
    }
    fn capture_prune(&self, inner: &Inner, request: Request) -> Result<CompanionPrune, String> {
        ensure(self.snapshot_token() == request.host_token, CHANGED)?;
        let (removals, sql_references) =
            self.prune_removals(inner, &request.retained, &request.managed)?;
        Ok(CompanionPrune {
            request,
            revision: self.record_revision.load(Ordering::Acquire),
            removals,
            heads: inner.saved_heads.clone(),
            publications: inner
                .publications
                .iter()
                .map(|(hash, panel)| (hash.clone(), panel.ui_id.clone()))
                .collect(),
            assignments: inner
                .record
                .instances
                .iter()
                .map(|a| {
                    (
                        a.instance_id.clone(),
                        a.publication_hash.clone(),
                        a.ownership
                            .as_ref()
                            .map(|owner| owner.baseline_publication_hash.clone()),
                    )
                })
                .collect(),
            sessions: inner
                .sessions
                .iter()
                .map(|(id, session)| (id.clone(), session.token.publication_hash.clone()))
                .collect(),
            sql_references,
        })
    }
    /// Read-only preview; no expiry, persistence or source callback runs here.
    pub fn companion_prune_preview(&self, value: &Value) -> Result<CompanionPrune, String> {
        let request = request(value)?;
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        self.capture_prune(&inner, request)
    }
    /// Recompute under the hub lock. The caller holds its profile lock across
    /// this call; SQLite also checks its current profile dependency in the writer.
    pub fn companion_prune_admitted(
        &self,
        plan: &CompanionPrune,
        value: &Value,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        let request = request(value)?;
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        ensure(self.capture_prune(&inner, request)? == *plan, CHANGED)?;
        let result = self.prune_commit(
            &mut inner,
            &plan.removals,
            Some(&plan.sql_references),
            &mut || admit(),
        )?;
        drop(inner);
        self.notify_presence();
        Ok(result)
    }
    pub(in crate::hub::content) fn prune_commit(
        &self,
        inner: &mut Inner,
        remove: &Removals,
        references: Option<&Hashes>,
        admit: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Value, String> {
        if remove.is_empty() {
            admit()?;
            return Ok(json!({"removed":0}));
        }
        let old_heads = inner.saved_heads.clone();
        let mut removed = BTreeMap::new();
        for hash in remove.keys() {
            removed.insert(hash.clone(), inner.publications.remove(hash).unwrap());
        }
        inner
            .saved_heads
            .retain(|_, hash| !removed.contains_key(hash));
        let result = (|| {
            if let Some(storage) = &self.storage {
                let state = Zeroizing::new(
                    serde_json::to_vec(&inner.record).map_err(|_| "Cannot encode host state.")?,
                );
                if let Some(store) = storage.host_snapshot_store() {
                    let content = Self::content_bytes(inner)?;
                    match references {
                        Some(references) => {
                            store.write_host_prune_admitted(&state, &content, references, admit)
                        }
                        None => store.write_host_snapshot_admitted(&state, &content, admit),
                    }
                } else {
                    storage.write_admitted(&state, admit)
                }
            } else {
                admit()
            }
        })();
        if let Err(error) = result {
            inner.publications.append(&mut removed);
            inner.saved_heads = old_heads;
            return Err(error);
        }
        // Failed admission leaves both content and in-flight proofs unchanged.
        self.record_revision.fetch_add(1, Ordering::AcqRel);
        self.record_changes.notify();
        Ok(json!({"removed":removed.len()}))
    }
}
