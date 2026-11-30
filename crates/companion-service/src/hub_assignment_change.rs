//! Passive direct-assignment previews and persistence-first local approval.
use super::*;
use std::sync::atomic::Ordering;

const CHANGED: &str = "Companion assignment changed; refresh the approval preview.";

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Request {
    client_id: String,
    command: String,
    instance_id: String,
    companion_id: Option<String>,
    publication_hash: Option<String>,
    expected_host_token: String,
}

/// Opaque authority for the exact assignment and live effects shown locally.
/// Credential and session identities remain private digests.
#[derive(Clone, PartialEq, Eq)]
pub struct CompanionAssignmentChange {
    request: Request,
    revision: u64,
    identity: String,
    summary: String,
    effective_publication: Option<String>,
    target_client: Option<Value>,
}
impl CompanionAssignmentChange {
    pub fn requester(&self) -> &str {
        &self.request.client_id
    }
    pub fn command(&self) -> &str {
        &self.request.command
    }
    pub fn instance_id(&self) -> &str {
        &self.request.instance_id
    }
    pub fn companion_id(&self) -> Option<&str> {
        self.request.companion_id.as_deref()
    }
    pub fn publication_hash(&self) -> Option<&str> {
        self.effective_publication.as_deref()
    }
    pub fn target_client(&self) -> Option<&Value> {
        self.target_client.as_ref()
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
    pub fn summary(&self) -> String {
        self.summary.clone()
    }
}

fn request(value: &Value) -> Result<Request, String> {
    let parsed: Request = serde_json::from_value(value.clone())
        .map_err(|_| "Invalid companion assignment change.")?;
    ensure(id(&parsed.instance_id), "Invalid controller instance.")?;
    ensure(
        !parsed.client_id.is_empty()
            && parsed.client_id.len() <= 256
            && parsed
                .client_id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')),
        "Invalid assignment requester.",
    )?;
    let object = value
        .as_object()
        .ok_or("Invalid companion assignment change.")?;
    let valid = match parsed.command.as_str() {
        "companion_assign" => {
            parsed.companion_id.as_deref().is_some_and(id)
                && parsed.publication_hash.as_deref().is_some_and(digest_id)
        }
        "companion_takeover" => {
            parsed.companion_id.as_deref().is_some_and(id)
                && !object.contains_key("publicationHash")
        }
        "companion_unassign" => {
            !object.contains_key("companionId") && !object.contains_key("publicationHash")
        }
        _ => false,
    };
    ensure(valid, "Invalid companion assignment change.")?;
    Ok(parsed)
}

fn display_label(value: &str) -> String {
    value.chars().flat_map(|character| {
        if character.is_control() || matches!(character,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            character.escape_default().collect::<Vec<_>>()
        } else { vec![character] }
    }).collect()
}

fn capture(
    inner: &Inner,
    request: &Request,
    revision: u64,
) -> Result<CompanionAssignmentChange, String> {
    let prior = inner
        .record
        .instances
        .iter()
        .find(|item| item.instance_id == request.instance_id);
    if request.command != "companion_assign" {
        ensure(prior.is_some(), "Unknown controller instance.")?;
    }
    let source = prior
        .map(|item| {
            inner
                .record
                .credentials
                .iter()
                .find(|credential| credential.companion_id == item.companion_id)
                .ok_or("The assigned companion is no longer paired.")
        })
        .transpose()?;
    let target = request
        .companion_id
        .as_ref()
        .map(|companion| {
            inner
                .record
                .credentials
                .iter()
                .find(|credential| credential.companion_id == *companion)
                .ok_or("Pair the new installation before assignment.")
        })
        .transpose()?;
    let publication = match request.command.as_str() {
        "companion_assign" => Some(request.publication_hash.as_deref().unwrap()),
        "companion_takeover" => Some(prior.unwrap().publication_hash.as_str()),
        _ => None,
    }
    .map(|publication| {
        inner
            .publications
            .get(publication)
            .ok_or("Publish the assigned panel before assignment.")
    })
    .transpose()?;
    if let (Some(target), Some(publication)) = (target, publication) {
        Hub::validate_assignment_target(inner, &target.companion_id, publication)?;
    }
    if prior.is_none() {
        ensure(
            inner.record.instances.len() < MAX_INSTANCES,
            "Instance budget exhausted.",
        )?;
    }
    let sessions = inner
        .sessions
        .iter()
        .filter(|(_, item)| item.token.source_id == request.instance_id)
        .map(|(id, item)| {
            json!([
                id,
                item.connection,
                item.transport,
                item.client_id,
                item.companion_id,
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
        .filter(|(_, owner)| {
            source.is_some_and(|source| source.companion_id == **owner)
                || target.is_some_and(|target| target.companion_id == **owner)
        })
        .collect::<Vec<_>>();
    let publication_identity = publication.map(|item| {
        json!([
            item.publication_hash,
            item.capability_fingerprint,
            item.ui_id,
            item.title,
            item.controls,
            item.requires_browser_companion()
        ])
    });
    let target_client = target.map(|client| {
        let (profile, error) = match Hub::connection_render_profile(inner, &client.companion_id) {
            Ok(profile) => (profile, None),
            Err(error) => (None, Some(error)),
        };
        json!({
            "kind": client.kind,
            "connected": inner.connections.values().any(|owner| owner == &client.companion_id),
            "renderProfile": profile,
            "renderProfileError": error,
        })
    });
    let bytes = Zeroizing::new(
        serde_json::to_vec(&(
            prior,
            source,
            target,
            publication_identity,
            sessions,
            connections,
        ))
        .map_err(|_| "Cannot capture companion assignment.")?,
    );
    let old = source.map_or_else(
        || "unassigned".to_owned(),
        |item| format!("{} ({})", display_label(&item.name), item.companion_id),
    );
    let destination =
        target.map(|item| format!("{} ({})", display_label(&item.name), item.companion_id));
    let panel = publication
        .map(|item| format!("{} ({})", display_label(&item.title), item.publication_hash))
        .or_else(|| {
            prior.map(|item| {
                format!(
                    "{} ({})",
                    display_label(&item.definition.name),
                    item.publication_hash
                )
            })
        })
        .unwrap_or_default();
    let summary = match request.command.as_str() {
        "companion_assign" => format!("Assign instance {}.\nCurrent owner: {}\nDestination: {}\nPanel: {}\nExisting input sessions will stop and profile ownership will be cleared.",
            request.instance_id, old, destination.unwrap(), panel),
        "companion_takeover" => format!("Transfer instance {}.\nCurrent owner: {}\nDestination: {}\nPanel: {}\nExisting input sessions will stop and profile ownership will be cleared.",
            request.instance_id, old, destination.unwrap(), panel),
        _ => format!("Unassign instance {}.\nCurrent owner: {}\nPanel: {}\nPanel access and existing input sessions will stop; the source descriptor will be removed.", request.instance_id, old, panel),
    };
    Ok(CompanionAssignmentChange {
        request: request.clone(),
        revision,
        identity: hash(&bytes),
        summary,
        effective_publication: publication.map(|item| item.publication_hash.clone()),
        target_client,
    })
}

impl Hub {
    /// Observe authority without expiring sessions or invoking source callbacks.
    pub fn companion_assignment_preview(
        &self,
        value: &Value,
    ) -> Result<CompanionAssignmentChange, String> {
        let request = request(value)?;
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        ensure(
            self.snapshot_token() == request.expected_host_token,
            CHANGED,
        )?;
        capture(
            &inner,
            &request,
            self.record_revision.load(Ordering::Acquire),
        )
    }

    /// Final admission runs under the persistence writer before any live effect.
    pub fn companion_assignment_admitted(
        &self,
        plan: &CompanionAssignmentChange,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        let mut inner = self.mutation();
        let revision = self.record_revision.load(Ordering::Acquire);
        ensure(
            self.snapshot_token() == plan.request.expected_host_token,
            CHANGED,
        )?;
        ensure(capture(&inner, &plan.request, revision)? == *plan, CHANGED)?;
        let instance = plan.instance_id();
        let previous = inner
            .record
            .instances
            .iter()
            .find(|item| item.instance_id == instance)
            .cloned();
        let mut record = inner.record.clone();
        match plan.command() {
            "companion_assign" => {
                let publication = &inner.publications[plan.publication_hash().unwrap()];
                record.instances.retain(|item| item.instance_id != instance);
                record.instances.push(Assignment {
                    instance_id: instance.into(),
                    companion_id: plan.companion_id().unwrap().into(),
                    publication_hash: publication.publication_hash.clone(),
                    definition: publication.definition(instance),
                    ownership: None,
                });
            }
            "companion_takeover" => {
                let assignment = record
                    .instances
                    .iter_mut()
                    .find(|item| item.instance_id == instance)
                    .unwrap();
                assignment.companion_id = plan.companion_id().unwrap().into();
                assignment.ownership = None;
            }
            _ => record.instances.retain(|item| item.instance_id != instance),
        }
        self.persist_admitted(&record, &mut || {
            ensure(
                self.record_revision.load(Ordering::Acquire) == revision.saturating_add(1),
                CHANGED,
            )?;
            admit()
        })?;
        // Publish committed authority and retire ALL affected session identities
        // before invoking even the first fallible source callback.
        inner.record = record;
        let sessions = inner
            .sessions
            .iter()
            .filter(|(_, item)| item.token.source_id == instance)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        let mut retired = Vec::new();
        for id in sessions {
            if let Some(mut session) = inner.sessions.remove(&id) {
                if let Some(wake) = session.feedback_wake.take().and_then(|wake| wake.upgrade()) {
                    wake.notify();
                }
                retired.push(session);
            }
        }
        if let Some(previous) = previous {
            display::clear_companion(&mut inner, &previous.companion_id);
        }
        if let Some(companion) = plan.companion_id() {
            display::clear_companion(&mut inner, companion);
        }
        if plan.command() != "companion_takeover" {
            inner.feedback.remove(instance);
        } else {
            let now = inner.last_now;
            if let Some(feedback) = inner.feedback.get_mut(instance) {
                feedback.disconnect(now);
            }
        }
        let mut failures = Vec::new();
        for session in retired {
            if session.armed && self.sink.loss(&session.token).is_err() {
                failures.push("input cleanup");
            }
        }
        let mut result = match plan.command() {
            "companion_assign" => {
                let definition = inner
                    .record
                    .instances
                    .iter()
                    .find(|item| item.instance_id == instance)
                    .unwrap()
                    .definition
                    .clone();
                if self.sink.register(definition).is_err() {
                    failures.push("descriptor update");
                }
                json!({"assigned":true,"instanceId":instance})
            }
            "companion_takeover" => json!({"takenOver":true,"instanceId":instance}),
            _ => {
                if self.sink.unregister(instance).is_err() {
                    failures.push("descriptor removal");
                }
                json!({"unassigned":true})
            }
        };
        if !failures.is_empty() {
            failures.sort_unstable();
            failures.dedup();
            // Fixed bounded categories never expose arbitrary callback payloads.
            let diagnostic = format!(
                "Companion assignment committed. Source cleanup needs attention for {}.",
                failures.join(", ")
            );
            inner.diagnostic = Some(diagnostic.clone());
            result["cleanupDiagnostic"] = json!(diagnostic);
        }
        drop(inner);
        self.notify_presence();
        self.notify_panel_operations();
        Ok(result)
    }
}
