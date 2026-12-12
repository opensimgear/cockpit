use crate::{
    persistence::{SealedSqliteStore, StateStorage},
    publication::{digest_id, ensure, hash, id, label},
    *,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::Path,
    sync::{Arc, Mutex},
    time::Instant,
};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

#[path="hub_presence.rs"]
mod presence;

#[path="hub_deadlines.rs"]
mod deadlines;
#[path="hub_pairing_approval.rs"]
mod pairing_approval;
pub use pairing_approval::PairingApproval;
#[path="hub_revocation.rs"]
mod revocation;
pub use revocation::CompanionRevocation;
#[path="hub_usb_forget.rs"]
mod usb_forget;
pub use usb_forget::UsbProvisionAuthorization;
#[path="hub_pairing_offer.rs"]
mod pairing_offer;
#[path="hub_assignment_change.rs"]
mod assignment_change;
pub use assignment_change::CompanionAssignmentChange;

#[path="host_content/mod.rs"]
mod content;
#[path="hub_display.rs"]
mod display;
#[path="hub_retirement.rs"]
mod retirement;
#[cfg(all(debug_assertions, feature = "reactive-qualification"))]
#[path = "hub_lease_qualification.rs"]
pub mod lease_qualification;
pub use content::{SavedPanel,CompanionPrune,CompanionSelectionApproval};

pub const LEASE_MS: u64 = 1500;
pub const PANEL_PREPARATION_LEASE_MS: u64 = 30_000;
pub const PAIRING_MS: u64 = 60_000;
pub const MAX_CLIENTS: usize = 8;
pub const MAX_SESSIONS: usize = 512;
pub const MAX_INSTANCES: usize = 32;

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Credential {
    companion_id: String,
    name: String,
    token_hash: String,
    #[serde(default = "unknown_kind")]
    kind: String,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AssignmentOwner {
    owner: String,
    revision: u64,
    baseline_hash: String,
    baseline_publication_hash: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Assignment {
    instance_id: String,
    companion_id: String,
    publication_hash: String,
    definition: SourceDefinition,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ownership: Option<AssignmentOwner>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    host_id: String,
    credentials: Vec<Credential>,
    instances: Vec<Assignment>,
}
fn unknown_kind() -> String {
    "unknown".into()
}
struct CodeOffer {
    offer_id: Option<String>,
    code: Zeroizing<String>,
    payload: Value,
    expires: u64,
    attempts: u8,
}
struct Offer {
    id: String,
    secret_hash: String,
    expires: u64,
    consumed: bool,
    auto_approve: bool,
    kind: String,
    provision: Option<UsbProvisionOffer>,
}
struct UsbProvisionOffer {
    companion_id: String,
    name: String,
    credential_hash: String,
    request_id: String,
    authorize: UsbProvisionAuthorization,
}
struct Pending {
    offer_id: String,
    kind: String,
    companion_id: String,
    name: String,
    secret_hash: String,
    expires: u64,
    token: Option<Zeroizing<String>>,
}

fn pairing_reply(inner: &Inner, request_id: &str, pending: &Pending) -> Value {
    let Some(token) = &pending.token else {
        return json!({"ok":true,"type":"pair-pending","requestId":request_id});
    };
    let assignments = inner.record.instances.iter()
        .filter(|assignment| assignment.companion_id == pending.companion_id)
        .map(|assignment| json!({"instanceId":assignment.instance_id,"publicationHash":assignment.publication_hash,"name":assignment.definition.name}))
        .collect::<Vec<_>>();
    json!({"ok":true,"type":"paired","requestId":request_id,"token":token.as_str(),
        "hostId":inner.record.host_id,"companionId":pending.companion_id,"assignments":assignments})
}
#[derive(Clone)]
struct Session {
    connection: String,
    transport: SourceTransport,
    client_id: String,
    companion_id: String,
    token: SourceToken,
    armed: bool,
    baseline_pending: bool,
    panel_error: bool,
    operation: Option<Value>,
    exhausted: bool,
    sequence: u64,
    heartbeat: u64,
    last_seen: u64,
    #[cfg(all(debug_assertions, feature = "reactive-qualification"))]
    lease_evidence: lease_qualification::Evidence,
    batches: VecDeque<u64>,
    values: BTreeMap<String, InputValue>,
    feedback_cursor: crate::feedback::FeedbackCursor,
    feedback_wake: Option<std::sync::Weak<osg_streams::NativeWake>>,
    feedback_stream_resync: Option<u64>,
}
fn preparing_panel(session: &Session) -> bool {
    !session.armed && !session.panel_error && (session.baseline_pending || session.operation.as_ref().is_some_and(|operation|
        matches!(operation["phase"].as_str(),Some("checking-cache"|"downloading"|"rendering"))))
}
fn operation_for_session(frame: &Value, session: &Session) -> Result<Option<Value>, String> {
    let Some(operation) = frame.get("operation") else { return Ok(None); };
    let operation = crate::operation::validate_panel_operation(operation,
        &session.token.source_id, &session.token.publication_hash)?;
    ensure(operation.get("sessionId").is_none_or(|v|v == &session.token.session_id)
        && operation.get("generation").is_none_or(|v|v.as_str() == Some(session.token.generation.to_string().as_str())), "Panel operation belongs to another session.")?;
    if let Some(previous) = &session.operation {
        let attempt = |value: &Value|value.as_u64().or_else(||value.as_str().and_then(|s|s.parse::<u64>().ok()));
        if let (Some(old), Some(new)) = (attempt(&previous["attemptId"]), attempt(&operation["attemptId"])) {
            ensure(new >= old, "Obsolete panel operation attempt.")?;
            if new == old {
                ensure(operation["completedBytes"].as_u64().unwrap_or(0) >= previous["completedBytes"].as_u64().unwrap_or(0)
                    && operation["totalBytes"].as_u64().unwrap_or(0) >= previous["totalBytes"].as_u64().unwrap_or(0), "Obsolete panel operation progress.")?;
            }
        }
    }
    Ok(Some(operation))
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceTransport { Network, Usb }
#[derive(Clone, Debug)]
pub struct ResourceCompanion {
    pub companion_id: String,
    pub name: String,
    pub kind: String,
    pub instance_id: String,
    pub instances: Vec<String>,
    pub connected: bool,
    pub identity_fingerprint: String,
}
struct Inner {
    record: Record,
    publications: BTreeMap<String, Publication>,
    saved_heads:BTreeMap<String,String>,
    offer: Option<Offer>,
    code_offer: Option<CodeOffer>,
    pending: BTreeMap<String, Pending>,
    pairing_readers: BTreeMap<String, pairing_subscription::PairingReader>,
    connections: BTreeMap<String, String>,
    assignment_wakes: BTreeMap<String, std::sync::Weak<osg_streams::NativeWake>>,
    display_reports: BTreeMap<String, display::DisplayReport>,
    render_profiles: BTreeMap<String, Value>,
    sessions: BTreeMap<String, Session>,
    used_sessions: BTreeSet<String>,
    feedback: BTreeMap<String, crate::feedback::FeedbackBook>,
    last_now: u64,
    diagnostic: Option<String>,
}

#[derive(Clone)]
pub struct Hub {
    inner: Arc<Mutex<Inner>>,
    sink: Arc<dyn SourceSink>,
    storage: Option<Arc<dyn StateStorage>>,
    started: Arc<Instant>,
    runtime_identity: Arc<String>,
    record_revision: Arc<std::sync::atomic::AtomicU64>,
    confirmed_assignments: Arc<Mutex<BTreeMap<String, u64>>>,
    panel_operation_wakes: Arc<Mutex<Vec<std::sync::Weak<osg_streams::NativeWake>>>>,
    presence: presence::Signal,
    record_changes: presence::Signal,
    deadline_wakes: Arc<Mutex<Vec<std::sync::Weak<mio::Waker>>>>,
}
pub struct NullSourceSink;
impl SourceSink for NullSourceSink {
    fn register(&self, _: SourceDefinition) -> Result<(), String> {
        Ok(())
    }
    fn baseline(&self, _: &SourceToken, _: u64, _: &[SourceChange]) -> Result<(), String> {
        Ok(())
    }
    fn changes(&self, _: &SourceToken, _: u64, _: &[SourceChange]) -> Result<(), String> {
        Ok(())
    }
    fn loss(&self, _: &SourceToken) -> Result<(), String> {
        Ok(())
    }
}

fn random_secret() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Secure randomness is unavailable.")?;
    let value = URL_SAFE_NO_PAD.encode(bytes);
    bytes.zeroize();
    Ok(value)
}
fn secret_valid(secret: &str) -> bool {
    secret.len() == 43
        && URL_SAFE_NO_PAD
            .decode(secret)
            .is_ok_and(|v| v.len() == 32 && URL_SAFE_NO_PAD.encode(v) == secret)
}
fn equal_hash(a: &str, b: &str) -> bool {
    bool::from(a.as_bytes().ct_eq(b.as_bytes()))
}
pub(crate) fn counter(value: &Value) -> Result<u64, String> {
    let s = value.as_str().ok_or("Counter must be a decimal string.")?;
    ensure(
        !s.is_empty()
            && s.len() <= 20
            && (s == "0" || !s.starts_with('0'))
            && s.bytes().all(|b| b.is_ascii_digit()),
        "Invalid decimal counter.",
    )?;
    s.parse().map_err(|_| "Counter overflow.".into())
}
fn field<'a>(v: &'a Value, name: &str) -> Result<&'a str, String> {
    v[name].as_str().ok_or_else(|| format!("Missing {name}."))
}
pub(crate) fn exact(v: &Value, required: &[&str], optional: &[&str]) -> Result<(), String> {
    let map = v.as_object().ok_or("Expected message object.")?;
    ensure(
        required.iter().all(|k| map.contains_key(*k))
            && map
                .keys()
                .all(|k| required.contains(&k.as_str()) || optional.contains(&k.as_str())),
        "Unknown or missing message field.",
    )
}

impl Hub {
    fn connection_render_profile(inner:&Inner,companion:&str)->Result<Option<Value>,String>{
        let connections=inner.connections.iter().filter(|(_,owner)|owner.as_str()==companion).map(|(id,_)|id).collect::<Vec<_>>();
        let profiles=connections.iter().filter_map(|id|inner.render_profiles.get(*id)).collect::<Vec<_>>();
        let Some(first)=profiles.first() else{return Ok(None)};
        ensure(profiles.len()==connections.len(),"A renderer profile is missing on one active connection.")?;
        ensure(profiles.iter().all(|profile|*profile==*first),"Active connections report conflicting renderer profiles.")?;
        Ok(Some((*first).clone()))
    }
    /// Current authenticated content metadata. It grants no source/input lease
    /// and is discarded on disconnect/revoke rather than restoring authority.
    pub fn render_profile(&self,companion:&str)->Result<Option<Value>,String>{
        let inner=self.inner.lock().unwrap_or_else(|p|p.into_inner());
        ensure(id(companion)&&inner.record.credentials.iter().any(|item|item.companion_id==companion),"Unknown companion installation.")?;
        Self::connection_render_profile(&inner,companion)
    }
    /// Static target diagnostics for a retained, already admitted publication.
    /// Availability and final frame preflight are still checked by the renderer.
    pub fn publication_renderer_issues(&self,hash:&str,profile:&Value)->Result<Vec<crate::render_profile::RenderCompatibilityIssue>,String>{
        let document=self.publication_document(hash)?;
        crate::render_profile::check_document(&document,profile)
    }
    pub fn new(host_id: String, sink: Arc<dyn SourceSink>) -> Self {
        Self::from_record(
            Record {
                host_id,
                credentials: vec![],
                instances: vec![],
            },
            sink,
            None,
            None,
        )
        .expect("new host identity must be valid")
    }
    pub fn open(path: impl AsRef<Path>, sink: Arc<dyn SourceSink>) -> Result<Self, String> {
        Self::with_storage(
            Arc::new(SealedSqliteStore::new(
                path.as_ref().join("companion-host-state.dpapi"),
            )),
            sink,
        )
    }
    /// Inspect retained local metadata without creating a host identity or store.
    pub fn open_existing(path: impl AsRef<Path>, sink: Arc<dyn SourceSink>) -> Result<Option<Self>, String> {
        Self::with_existing_storage(Arc::new(SealedSqliteStore::new(
            path.as_ref().join("companion-host-state.dpapi"),
        )), sink)
    }
    pub fn with_existing_storage(storage:Arc<dyn StateStorage>,sink:Arc<dyn SourceSink>)->Result<Option<Self>,String>{
        let snapshot=content::load(storage.as_ref())?;
        let Some(bytes)=snapshot.state else{return Ok(None)};
        let record=serde_json::from_slice(&bytes).map_err(|_|"Invalid protected companion host state.")?;
        Self::from_record(record,sink,Some(storage),snapshot.content).map(Some)
    }
    pub fn with_storage(storage:Arc<dyn StateStorage>,sink:Arc<dyn SourceSink>)->Result<Self,String>{
        let snapshot=content::load(storage.as_ref())?;
        let record=match snapshot.state {
            Some(bytes)=>serde_json::from_slice(&bytes).map_err(|_|"Invalid protected companion host state.")?,
            None=>{
                let record=Record{host_id:uuid::Uuid::new_v4().to_string(),credentials:vec![],instances:vec![]};
                let bytes=Zeroizing::new(serde_json::to_vec(&record).map_err(|_|"Cannot encode host identity.")?);
                if let Some(store)=storage.host_snapshot_store(){store.write_host_snapshot(&bytes,b"{\"publications\":[],\"savedHeads\":{}}")?;}else{storage.write(&bytes)?;}
                record
            }
        };
        Self::from_record(record,sink,Some(storage),snapshot.content)
    }
    fn from_record(
        record: Record,
        sink: Arc<dyn SourceSink>,
        storage: Option<Arc<dyn StateStorage>>,
        content:Option<Vec<u8>>,
    ) -> Result<Self, String> {
        ensure(
            id(&record.host_id)
                && record.credentials.len() <= 32
                && record.instances.len() <= MAX_INSTANCES,
            "Invalid companion state identity/budget.",
        )?;
        let (publications,saved_heads)=content::decode(content.as_deref())?;
        let mut clients = BTreeSet::new();
        let mut token_hashes = BTreeSet::new();
        for c in &record.credentials {
            ensure(
                id(&c.companion_id)
                    && label(&c.name)
                    && c.token_hash.len() == 64
                    && c.token_hash
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    && token_hashes.insert(&c.token_hash)
                    && clients.insert(&c.companion_id),
                "Invalid saved companion credential.",
            )?;
        }
        let mut instances = BTreeSet::new();
        for a in &record.instances {
            ensure(
                id(&a.instance_id)
                    && instances.insert(&a.instance_id)
                    && clients.contains(&a.companion_id)
                    && digest_id(&a.publication_hash)
                    && a.definition.source_id == a.instance_id
                    && a.definition.publication_hash == a.publication_hash
                    && label(&a.definition.name)
                    && a.definition.controls.len() <= 128
                    && a.ownership.as_ref().is_none_or(|owner|
                        uuid::Uuid::parse_str(&owner.owner).is_ok_and(|id|id.to_string()==owner.owner)
                        && owner.revision > 0 && digest_id(&owner.baseline_hash)
                        && digest_id(&owner.baseline_publication_hash)),
                "Invalid saved companion assignment.",
            )?;
            let mut controls = BTreeSet::new();
            for control in &a.definition.controls {
                ensure(
                    id(&control.id)
                        && controls.insert(&control.id)
                        && control.accepts(&control.fallback()),
                    "Invalid saved companion control descriptor.",
                )?;
            }
            sink.register(a.definition.clone())?;
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(Inner {
                record,
                publications,
                saved_heads,
                offer: None,
                code_offer: None,
                pending: BTreeMap::new(),
                pairing_readers: BTreeMap::new(),
                connections: BTreeMap::new(),
                assignment_wakes: BTreeMap::new(),
                display_reports: BTreeMap::new(),
                render_profiles: BTreeMap::new(),
                sessions: BTreeMap::new(),
                used_sessions: BTreeSet::new(),
                feedback: BTreeMap::new(),
                last_now: 0,
                diagnostic: None,
            })),
            sink,
            storage,
            started: Arc::new(Instant::now()),
            runtime_identity: Arc::new(uuid::Uuid::new_v4().to_string()),
            record_revision: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            confirmed_assignments: Arc::new(Mutex::new(BTreeMap::new())),
            panel_operation_wakes: Arc::new(Mutex::new(Vec::new())),
            presence: presence::Signal::default(),
            record_changes: presence::Signal::default(),
            deadline_wakes: Arc::new(Mutex::new(Vec::new())),
        })
    }

    /// Trusted local mapping boundary. This is deliberately not a wire command.
    /// Retained source descriptors alone do not grant mapping authority after revoke.
    pub fn assigned_publication(&self, instance_id: &str) -> Result<Publication, String> {
        ensure(id(instance_id), "Invalid controller instance.")?;
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let assignment = inner
            .record
            .instances
            .iter()
            .find(|assignment| assignment.instance_id == instance_id)
            .ok_or("The controller instance is not assigned to a trusted companion.")?;
        ensure(
            inner
                .record
                .credentials
                .iter()
                .any(|credential| credential.companion_id == assignment.companion_id),
            "The companion installation is no longer authorized.",
        )?;
        let publication = inner
            .publications
            .get(&assignment.publication_hash)
            .ok_or("Make the assigned panel revision available again before mapping it.")?;
        ensure(
            publication.definition(instance_id) == assignment.definition,
            "The assigned publication descriptor changed; reconcile the assignment explicitly.",
        )?;
        Ok(publication.clone())
    }

    /// Durable pairing/assignment membership, independent of live sessions or
    /// publication availability. Retained sink descriptors can outlive revoke.
    pub fn resource_instance_ids(&self) -> BTreeSet<String> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.record.instances.iter()
            .filter(|assignment| inner.record.credentials.iter().any(|credential| credential.companion_id == assignment.companion_id))
            .map(|assignment| assignment.instance_id.clone()).collect()
    }

    /// Paired installations are components even before a panel is assigned.
    /// A stable native default slot is prospective metadata, never an assignment.
    pub fn resource_companions(&self) -> Vec<ResourceCompanion> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.record.credentials.iter().map(|credential| {
            let mut instances=inner.record.instances.iter().filter(|assignment|assignment.companion_id==credential.companion_id)
                .map(|assignment|assignment.instance_id.clone()).collect::<Vec<_>>();
            instances.sort();
            ResourceCompanion {
                companion_id:credential.companion_id.clone(),name:credential.name.clone(),kind:credential.kind.clone(),
                instance_id:instances.first().cloned().unwrap_or_else(||profile::profile_instance_id(&credential.companion_id)),instances,
                connected:inner.connections.values().any(|id|id==&credential.companion_id),
                identity_fingerprint:format!("sha256:{}",hash(format!("{}:{}:{}",self.runtime_identity.as_str(),credential.companion_id,credential.token_hash).as_bytes())),
            }
        }).collect()
    }

    /// Trusted local persistence boundary; never exposed as a wire operation.
    /// Metadata only: unlike operator status, this does not expire sessions or
    /// copy publication documents/assets while a profile editor is browsing.
    pub fn publication_summaries(&self) -> Vec<Value> {
        self.inner.lock().unwrap_or_else(|p|p.into_inner()).publications.values().map(|p|json!({
            "publicationHash":p.publication_hash,"capabilityFingerprint":p.capability_fingerprint,
            "uiId":p.ui_id,"title":p.title,"controlCount":p.controls.len(),"assetCount":p.assets.len()
        })).collect()
    }

    /// Read-only authoring metadata without copying retained image assets or opening a session.
    pub fn publication_document(&self, publication_hash:&str) -> Result<Value,String> {
        let inner=self.inner.lock().unwrap_or_else(|p|p.into_inner());
        let publication=inner.publications.get(publication_hash).ok_or("Choose an available saved panel.")?;
        serde_json::from_str(&publication.canonical_document).map_err(|error|error.to_string())
    }

    /// Trusted local persistence boundary; never exposed as a wire operation.
    pub fn publication_uploads(&self) -> Vec<PublicationUpload> {
        self.inner.lock().unwrap_or_else(|p|p.into_inner()).publications.values().map(|p|PublicationUpload {
            canonical_document:p.canonical_document.clone(),publication_hash:p.publication_hash.clone(),
            capability_fingerprint:Some(p.capability_fingerprint.clone()),assets:p.assets.clone(),
        }).collect()
    }
    pub fn now_ms(&self) -> u64 {
        self.started.elapsed().as_millis().min(u64::MAX as u128) as u64
    }
    pub fn host_id(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .record
            .host_id
            .clone()
    }
    fn persist(&self, record: &Record) -> Result<(), String> {
        self.persist_admitted(record, &mut || Ok(()))
    }
    fn persist_admitted(&self, record:&Record, admit:&mut dyn FnMut()->Result<(),String>)->Result<(),String>{
        // Even an uncertain attempted native edit expires in-flight metadata
        // proofs. This fence grants no ownership and is never a wire field.
        self.record_revision.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        self.record_changes.notify();
        if let Some(storage) = &self.storage {
            let bytes = Zeroizing::new(serde_json::to_vec(record).map_err(|e| e.to_string())?);
            if let Some(store)=storage.host_snapshot_store(){store.write_host_record_admitted(&bytes,admit)}else{storage.write_admitted(&bytes,admit)}
        }else{admit()}
    }
    fn persist_content(&self,record:&Record,inner:&Inner)->Result<(),String>{
        self.persist_content_admitted(record,inner,&mut || Ok(()))
    }
    fn persist_content_admitted(&self,record:&Record,inner:&Inner,admit:&mut dyn FnMut()->Result<(),String>)->Result<(),String>{
        self.record_revision.fetch_add(1,std::sync::atomic::Ordering::AcqRel);
        self.record_changes.notify();
        if let Some(storage)=&self.storage {
            let bytes=Zeroizing::new(serde_json::to_vec(record).map_err(|_|"Cannot encode host state.")?);
            if let Some(store)=storage.host_snapshot_store(){store.write_host_snapshot_admitted(&bytes,&Self::content_bytes(inner)?,admit)}else{storage.write_admitted(&bytes,admit)}
        }else{admit()}
    }
    fn disarm(&self, inner: &mut Inner, session_id: &str, reason: &str, remove: bool) {
        let _ = self.disarm_cleanup(inner, session_id, reason, remove);
    }
    fn disarm_cleanup(&self, inner: &mut Inner, session_id: &str, reason: &str, remove: bool) -> Option<String> {
        let mut cleanup_error = None;
        if let Some(mut session) = inner.sessions.remove(session_id) {
            if let Some(wake) = session.feedback_wake.take().and_then(|wake| wake.upgrade()) { wake.notify(); }
            if session.armed {
                if let Err(error) = self.sink.loss(&session.token) {
                    inner.diagnostic = Some(format!("Source cleanup failed: {error}"));
                    cleanup_error = Some(error);
                }
            }
            if let Some(feedback) = inner.feedback.get_mut(&session.token.source_id) {
                feedback.disconnect(inner.last_now);
            }
            session.armed = false;
            session.feedback_stream_resync = None;
            session.sequence = 0;
            session.values.clear();
            if let Some(next) = session.token.generation.checked_add(1) {
                session.token.generation = next;
            } else {
                session.exhausted = true;
            }
            if !remove {
                inner.sessions.insert(session_id.into(), session);
            }
            if reason == "source-rejected" {
                inner.diagnostic =
                    Some("Companion source rejected input; fresh baseline required.".into());
            }
            self.notify_presence();
        }
        cleanup_error
    }
    fn expire(&self, inner: &mut Inner, now: u64) -> Result<(), String> {
        // Native workers may sample the monotonic clock before contending for this lock.
        // Reordering those trusted samples is not a protocol fault or client timestamp.
        let now = now.max(inner.last_now);
        inner.last_now = now;
        let pending = inner.pending.len();
        let expired_pairings = inner.pending.iter().filter(|(_, p)| p.expires <= now)
            .map(|(id, _)| id.clone()).collect::<Vec<_>>();
        for id in expired_pairings { Self::notify_pairing(inner, &id, Some("Pairing approval expired; create a new offer.")); }
        inner.pending.retain(|_, p| p.expires > now);
        if inner.pending.len() != pending { self.notify_presence(); }
        if inner.code_offer.as_ref().is_some_and(|o| o.expires <= now) {
            inner.code_offer = None;
        }
        if inner.offer.as_ref().is_some_and(|o| o.expires <= now) {
            inner.offer = None;
        }
        let expired: Vec<_> = inner
            .sessions
            .iter()
            .filter(|(_, s)| {
                now.saturating_sub(s.last_seen) >= if preparing_panel(s) { PANEL_PREPARATION_LEASE_MS } else { LEASE_MS }
            })
            .map(|(id, _)| id.clone())
            .collect();
        for id in expired {
            self.disarm(inner, &id, "lease-expired", true);
        }
        Ok(())
    }
    pub fn tick(&self, now_ms: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let sessions = inner.sessions.len();
        let _ = self.expire(&mut inner, now_ms);
        let removed = inner.sessions.len() < sessions;
        drop(inner);
        if removed { self.notify_panel_operations(); }
    }
    pub fn disconnect_connection(&self, connection_id: &str, now_ms: u64) {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let sessions = inner.sessions.len();
        let _ = self.expire(&mut inner, now_ms);
        let disconnected = inner.connections.remove(connection_id).is_some();
        Self::retire_pairing_reader(&mut inner, connection_id);
        Self::retire_assignment_reader(&mut inner, connection_id);
        inner.display_reports.remove(connection_id);
        inner.render_profiles.remove(connection_id);
        let ids: Vec<_> = inner
            .sessions
            .iter()
            .filter(|(_, s)| s.connection == connection_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in ids {
            self.disarm(&mut inner, &id, "connection-lost", true);
        }
        let removed = inner.sessions.len() < sessions;
        drop(inner);
        if removed { self.notify_panel_operations(); }
        if disconnected { self.notify_presence(); }
    }
    pub fn disconnect_all(&self) {
        Self::retire_pairing_readers(&mut self.inner.lock().unwrap_or_else(|p| p.into_inner()));
        let ids: Vec<_> = self
            .inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .connections
            .keys()
            .cloned()
            .collect();
        for id in ids {
            self.disconnect_connection(&id, self.now_ms());
        }
    }
    fn approve_pending(
        &self,
        inner: &mut Inner,
        request_id: &str,
        expected: Option<&str>,
    ) -> Result<Value, String> {
        self.approve_pending_admitted(inner, request_id, expected, || Ok(()))
    }
    fn approve_pending_admitted(
        &self,
        inner: &mut Inner,
        request_id: &str,
        expected: Option<&str>,
        mut admit: impl FnMut() -> Result<(), String>,
    ) -> Result<Value, String> {
        let pending = inner
            .pending
            .get(request_id)
            .ok_or("Pairing request expired or missing.")?;
        if let Some(expected) = expected {
            ensure(
                expected == pending.companion_id,
                "Pairing installation mismatch.",
            )?;
        }
        if pending.token.is_some() {
            return Ok(json!({"approved":true}));
        }
        let token = Zeroizing::new(random_secret()?);
        let credential = Credential {
            companion_id: pending.companion_id.clone(),
            name: pending.name.clone(),
            token_hash: hash(token.as_bytes()),
            kind: pending.kind.clone(),
        };
        let mut record = inner.record.clone();
        record
            .credentials
            .retain(|c| c.companion_id != credential.companion_id);
        ensure(
            record.credentials.len() < 32,
            "Paired companion budget exhausted.",
        )?;
        record.credentials.push(credential.clone());
        self.persist_admitted(&record, &mut admit)?;
        let sessions: Vec<_> = inner
            .sessions
            .iter()
            .filter(|(_, s)| s.companion_id == credential.companion_id)
            .map(|(id, _)| id.clone())
            .collect();
        for id in sessions {
            self.disarm(inner, &id, "credential-rotated", true);
        }
        inner
            .connections
            .retain(|_, c| c != &credential.companion_id);
        let connected=inner.connections.keys().cloned().collect::<BTreeSet<_>>();
        inner.display_reports.retain(|connection,_|connected.contains(connection));
        inner.record = record;
        inner.pending.get_mut(request_id).unwrap().token = Some(token);
        let replaced = inner.pending.iter().filter(|(id, pending)| id.as_str() != request_id
            && pending.companion_id == credential.companion_id && pending.token.is_some())
            .map(|(id, _)| id.clone()).collect::<Vec<_>>();
        for id in replaced { Self::notify_pairing(inner, &id, Some("Pairing approval was revoked or replaced.")); }
        Self::notify_pairing(inner, request_id, None);
        Ok(json!({"approved":true,"companionId":credential.companion_id}))
    }

    fn revoke_inner(&self,inner:&mut Inner,companion:&str)->Result<(),String>{
                let mut record = inner.record.clone();
                ensure(
                    record
                        .credentials
                        .iter()
                        .any(|c| c.companion_id == companion),
                    "Unknown companion.",
                )?;
                record.credentials.retain(|c| c.companion_id != companion);
                record.instances.retain(|a| a.companion_id != companion);
                self.commit_instance_removal(inner, &record, "revoked")?;
                let _ = self.finish_revocation(inner, record, companion);
        Ok(())
    }

    fn retain_publication(inner:&mut Inner,p:Publication)->Result<Value,String>{
        let existing=inner.publications.get(&p.publication_hash).map_or(0,Publication::bytes);
        ensure(inner.publications.len()<32||existing>0,"Native publication budget exhausted.")?;
        ensure(inner.publications.values().map(Publication::bytes).sum::<usize>()-existing+p.bytes()<=64*1024*1024,"Native publication bytes exceed 64 MiB.")?;
        let summary=json!({"publicationHash":p.publication_hash,"capabilityFingerprint":p.capability_fingerprint,"uiId":p.ui_id,"title":p.title});
        inner.publications.insert(p.publication_hash.clone(),p);Ok(summary)
    }
    fn validate_assignment_target(inner:&Inner,companion:&str,publication:&Publication)->Result<(),String>{
        ensure(!publication.requires_browser_companion()||!inner.record.credentials.iter().any(|credential|credential.companion_id==companion&&credential.kind=="esp32"),"Compiled widgets are currently supported by browser companions only.")
    }
    /// Explicit lower-level fixture insertion. This never relaxes the publication IPC contract.
    #[cfg(any(test,feature="legacy-test-fixtures"))]
    #[doc(hidden)]
    pub fn retain_legacy_test_fixture(&self,upload:PublicationUpload)->Result<Value,String>{
        let p=Publication::validate_legacy_test_fixture(upload)?;
        let mut inner=self.inner.lock().unwrap_or_else(|p|p.into_inner());
        Self::retain_publication(&mut inner,p)
    }
    pub fn command(&self, request: &Value) -> Result<Value, String> {
        // Publication verification may hash assets; it runs before acquiring session state.
        let published = if request["command"] == "companion_publish" {
            let upload = PublicationUpload {
                canonical_document: field(request, "canonicalDocument")?.into(),
                publication_hash: field(request, "publicationHash")?.into(),
                capability_fingerprint: request["capabilityFingerprint"]
                    .as_str()
                    .map(str::to_owned),
                assets: serde_json::from_value(request["assets"].clone())
                    .map_err(|_| "Invalid publication assets.")?,
            };
            Some(Publication::validate(upload)?)
        } else {
            None
        };
        let mut inner = self.mutation();
        let now = self.now_ms().max(inner.last_now);
        self.expire(&mut inner, now)?;
        if let Some(expected)=request.get("expectedHostToken") {
            ensure(expected.as_str()==Some(self.snapshot_token().as_str()),"Companion assignments changed. Refresh before saving.")?;
        }
        let command = request["command"].as_str().unwrap_or("");
        let result = match command {
            "companion_status" => Ok(self.status(&inner)),
            "companion_pair_offer" => {
                let secret = random_secret()?;
                let offer_id = uuid::Uuid::new_v4().to_string();
                let expires = now.saturating_add(PAIRING_MS);
                inner.offer = Some(Offer {
                    id: offer_id.clone(),
                    secret_hash: hash(secret.as_bytes()),
                    expires,
                    consumed: false,
                    auto_approve: request["autoApprove"] == true,
                    kind: request["kind"].as_str().filter(|s| ["browser","desktop","mobile","esp32"].contains(s)).unwrap_or("desktop").into(),
                    provision: None,
                });
                Ok(
                    json!({"secret":secret,"expiresAtMs":expires,"ttlMs":PAIRING_MS,"hostId":inner.record.host_id,"offerId":offer_id}),
                )
            }
            "companion_approve" | "companion_pair_approve" => {
                self.approve_pending(&mut inner, field(request, "requestId")?, request["companionId"].as_str())
            }
            "companion_pair_code" => {
                let payload = request["payload"].clone();
                let secret = payload["secret"].as_str().filter(|secret| secret_valid(secret)).ok_or("Create a pairing offer first.")?;
                let offer_id = inner.offer.as_ref().filter(|offer| equal_hash(&offer.secret_hash, &hash(secret.as_bytes())))
                    .map(|offer| offer.id.clone());
                let code = crate::pairing_code::new_code()?;
                inner.code_offer = Some(CodeOffer { offer_id, code: Zeroizing::new(code.clone()), payload, expires: now.saturating_add(PAIRING_MS), attempts: 0 });
                Ok(json!({"code":code,"ttlMs":PAIRING_MS}))
            }
            "companion_pair_cancel" => {
                inner.offer = None; inner.code_offer = None;
                let cancelled=inner.pending.iter().filter(|(_, p)| p.token.is_none()).map(|(id,_)|id.clone()).collect::<Vec<_>>();
                for id in cancelled { Self::notify_pairing(&mut inner, &id, Some("Pairing was cancelled by Cockpit.")); }
                inner.pending.retain(|_, p| p.token.is_some());
                Ok(json!({"cancelled":true}))
            }
            "companion_reject" => {
                let request_id = field(request, "requestId")?;
                ensure(
                    inner.pending.remove(request_id).is_some(),
                    "Unknown pairing request.",
                )?;
                Self::notify_pairing(&mut inner, request_id, Some("Pairing was rejected by Cockpit."));
                Ok(json!({"rejected":true}))
            }
            "companion_update" => {
                let companion=field(request,"companionId")?;
                let name=field(request,"name")?;
                ensure(label(name),"Enter a valid companion name.")?;
                let mut record=inner.record.clone();
                let client=record.credentials.iter_mut().find(|c|c.companion_id==companion).ok_or("Unknown companion.")?;
                client.name=name.into();
                self.persist(&record)?;inner.record=record;
                Ok(self.status(&inner))
            }
            "companion_revoke" => {
                let companion=field(request,"companionId")?;
                self.revoke_inner(&mut inner,companion)?;
                Ok(json!({"revoked":true}))
            }
            "companion_publish" => {
                let p = published.unwrap();
                if let Some(selection)=request.get("selection") {
                    ensure(request["saveAsLatest"]==true,"Selections require saving the panel head.")?;
                    self.publish_selection(&mut inner,p,selection)
                }else{self.publish_content(&mut inner,p,request["saveAsLatest"]==true)}
            }
            "companion_prune" => self.prune_content(&mut inner,request),
            "companion_unassign" => {
                let instance=field(request,"instanceId")?;
                let mut record=inner.record.clone();
                let companion=record.instances.iter().find(|a|a.instance_id==instance).map(|a|a.companion_id.clone()).ok_or("Unknown controller instance.")?;
                record.instances.retain(|a|a.instance_id!=instance);
                self.commit_instance_removal(&mut inner, &record, "assignment-removed")?;
                inner.record=record;
                display::clear_companion(&mut inner,&companion);
                inner.feedback.remove(instance);
                Ok(json!({"unassigned":true}))
            }
            "companion_assign" => {
                let instance = field(request, "instanceId")?;
                let companion = field(request, "companionId")?;
                let publication = field(request, "publicationHash")?;
                if let Some(expected) = request.get("expectedUnownedPublicationHash") {
                    let expected = expected.as_str().filter(|hash| digest_id(hash))
                        .ok_or("A valid expected unowned companion publication hash is required.")?;
                    ensure(inner.record.instances.iter().any(|assignment|
                        assignment.instance_id == instance && assignment.companion_id == companion
                            && assignment.publication_hash == expected && assignment.ownership.is_none()),
                        "The companion assignment changed or is owned by a profile; the saved panel update was rejected.")?;
                }
                ensure(
                    id(instance)
                        && inner
                            .record
                            .credentials
                            .iter()
                            .any(|c| c.companion_id == companion),
                    "Unknown companion or invalid instance.",
                )?;
                let p = inner
                    .publications
                    .get(publication)
                    .ok_or("Publish the assigned panel before assignment.")?;
                Self::validate_assignment_target(&inner,companion,p)?;
                let assignment = Assignment {
                    instance_id: instance.into(),
                    companion_id: companion.into(),
                    publication_hash: publication.into(),
                    definition: p.definition(instance),
                    ownership: None,
                };
                let previous_companion=inner.record.instances.iter().find(|a|a.instance_id==instance).map(|a|a.companion_id.clone());
                let mut record = inner.record.clone();
                record.instances.retain(|a| a.instance_id != instance);
                ensure(
                    record.instances.len() < MAX_INSTANCES,
                    "Instance budget exhausted.",
                )?;
                record.instances.push(assignment.clone());
                // Validate source shape before committing authority; existing active ownership is released first.
                let ids: Vec<_> = inner
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.token.source_id == instance)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in ids {
                    self.disarm(&mut inner, &id, "assignment-changed", true);
                }
                self.sink.register(assignment.definition.clone())?;
                self.persist(&record)?;
                inner.record = record;
                if let Some(previous)=previous_companion{display::clear_companion(&mut inner,&previous);}
                display::clear_companion(&mut inner,companion);
                inner.feedback.remove(instance);
                Ok(json!({"assigned":true,"instanceId":instance}))
            }
            "companion_takeover" => {
                let instance = field(request, "instanceId")?;
                let prior = inner
                    .record
                    .instances
                    .iter()
                    .find(|a| a.instance_id == instance)
                    .ok_or("Unknown controller instance.")?;
                let owner = request["companionId"]
                    .as_str()
                    .unwrap_or(&prior.companion_id);
                let prior_companion=prior.companion_id.clone();
                let owner_id=owner.to_owned();
                ensure(
                    inner
                        .record
                        .credentials
                        .iter()
                        .any(|c| c.companion_id == owner),
                    "Pair the new installation before takeover.",
                )?;
                let mut record = inner.record.clone();
                record
                    .instances
                    .iter_mut()
                    .find(|a| a.instance_id == instance)
                    .unwrap()
                    .companion_id = owner.into();
                record.instances.iter_mut().find(|a|a.instance_id==instance).unwrap().ownership = None;
                self.persist(&record)?;
                let ids: Vec<_> = inner
                    .sessions
                    .iter()
                    .filter(|(_, s)| s.token.source_id == instance)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in ids {
                    self.disarm(&mut inner, &id, "operator-takeover", true);
                }
                inner.record = record;
                display::clear_companion(&mut inner,&prior_companion);
                display::clear_companion(&mut inner,&owner_id);
                Ok(json!({"takenOver":true,"instanceId":instance}))
            }
            "companion_disconnect" => {
                let instance = request["instanceId"].as_str();
                let companion = request["companionId"].as_str();
                ensure(
                    instance.is_some() || companion.is_some(),
                    "Choose an instance or companion.",
                )?;
                let ids: Vec<_> = inner
                    .sessions
                    .iter()
                    .filter(|(_, s)| {
                        if let Some(i) = instance {
                            s.token.source_id == i
                        } else {
                            companion.is_some_and(|c| s.companion_id == c)
                        }
                    })
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in ids {
                    self.disarm(&mut inner, &id, "operator-disconnect", true);
                }
                Ok(json!({"disconnected":true}))
            }
            "companion_feedback" => Err("Raw feedback commands cannot assert output or simulator truth; use the configured native integration sink.".into()),
            _ => Err("Unknown local companion command.".into()),
        };
        drop(inner);
        if result.is_ok() && matches!(command, "companion_assign" | "companion_unassign" | "companion_revoke" | "companion_disconnect") {
            self.notify_panel_operations();
        }
        if result.is_ok() && matches!(command,
            "companion_approve" | "companion_pair_approve" | "companion_pair_cancel" | "companion_reject"
            | "companion_update" | "companion_revoke" | "companion_publish" | "companion_prune"
            | "companion_unassign" | "companion_assign" | "companion_takeover" | "companion_disconnect"
        ) {
            self.notify_presence();
        }
        result
    }
    fn status(&self, inner: &Inner) -> Value {
        json!({"hostId":inner.record.host_id,"snapshotToken":self.snapshot_token(),"diagnostic":inner.diagnostic,
            "clients":inner.record.credentials.iter().map(|client| {
                // The native adapter supplies each Session's transport. Kind,
                // display names and an authenticated connection cannot prove it.
                let transports=inner.sessions.values().filter(|session|session.companion_id==client.companion_id)
                    .map(|session|session.transport).collect::<BTreeSet<_>>();
                let (render_profile,render_error)=match Self::connection_render_profile(inner,&client.companion_id){Ok(value)=>(value,None),Err(error)=>(None,Some(error))};
                json!({"companionId":client.companion_id,"name":client.name,"kind":client.kind,
                    "renderProfile":render_profile,"renderProfileError":render_error,
                    "connected":inner.connections.values().any(|value|value==&client.companion_id),"transports":transports,
                    "displayReports":display::client_reports(inner,&client.companion_id),
                    "operation":inner.sessions.values().filter(|s|s.companion_id==client.companion_id).find_map(|s|s.operation.as_ref()),
                    "panelError":inner.sessions.values().filter(|s|s.companion_id==client.companion_id&&s.panel_error).map(|s|s.operation.as_ref().and_then(|o|o["message"].as_str()).unwrap_or("The screen cannot display the assigned panel. Remove unsupported content in the panel editor.")).next()})
            }).collect::<Vec<_>>(),
            "pending":inner.pending.iter().map(|(id,pending)|json!({"requestId":id,"companionId":pending.companion_id,"name":pending.name,"expiresAtMs":pending.expires,"approved":pending.token.is_some()})).collect::<Vec<_>>(),
            "instances":inner.record.instances.iter().map(|assignment| {
                let session=inner.sessions.values().find(|session|session.token.source_id==assignment.instance_id);
                json!({"instanceId":assignment.instance_id,"sourceId":assignment.instance_id,"companionId":assignment.companion_id,
                    "publicationHash":assignment.publication_hash,"name":assignment.definition.name,
                    "profileOwned":assignment.ownership.is_some(),
                    "connected":session.is_some(),"transport":session.map(|session|session.transport),
                    "armed":session.is_some_and(|session|session.armed),"generation":session.map(|session|session.token.generation.to_string()),
                    "sessionId":session.map(|session|&session.token.session_id),"operation":session.and_then(|session|session.operation.as_ref()),"values":session.map(|session|&session.values)})
            }).collect::<Vec<_>>(),
            "publications":inner.publications.values().map(|publication|json!({"publicationHash":publication.publication_hash,"capabilityFingerprint":publication.capability_fingerprint,"uiId":publication.ui_id,"title":publication.title,"controlCount":publication.controls.len(),"assetCount":publication.assets.len()})).collect::<Vec<_>>()})
    }
    pub fn handle_wire(&self, frame: Value, connection_id: &str, now_ms: u64) -> Value {
        self.handle_native_wire(frame, connection_id, now_ms, SourceTransport::Network)
    }
    /// Only the native serial adapter selects this entry. Peer payloads cannot
    /// claim a transport or alter the transport of an existing source owner.
    pub fn handle_serial_wire(&self, frame: Value, connection_id: &str, now_ms: u64) -> Value {
        self.handle_native_wire(frame, connection_id, now_ms, SourceTransport::Usb)
    }
    pub fn source_transport(&self, source_id: &str) -> Option<SourceTransport> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).sessions.values()
            .find(|session| session.armed && session.token.source_id == source_id).map(|session| session.transport)
    }
    /// Diagnostic only. A reported ready phase never supplies input authority.
    pub fn panel_operation(&self, instance: &str, publication: &str) -> Option<Value> {
        let inner = self.inner.lock().unwrap_or_else(|p|p.into_inner());
        if !inner.record.instances.iter().any(|a|a.instance_id == instance && a.publication_hash == publication) { return None; }
        inner.sessions.values().find(|s|s.token.source_id == instance && s.token.publication_hash == publication)
            .and_then(|s|s.operation.clone())
    }
    /// Register a native observer for trusted panel-operation commits.
    pub fn observe_panel_operations(&self, wake: Arc<osg_streams::NativeWake>) {
        let mut wakes = self.panel_operation_wakes.lock().unwrap_or_else(|p| p.into_inner());
        wakes.retain(|current| current.strong_count() > 0);
        if !wakes.iter().filter_map(std::sync::Weak::upgrade).any(|current| Arc::ptr_eq(&current, &wake)) {
            wakes.push(Arc::downgrade(&wake));
        }
    }
    pub fn notify_panel_operations(&self) {
        let mut wakes = self.panel_operation_wakes.lock().unwrap_or_else(|p| p.into_inner());
        wakes.retain(|wake| {
            if let Some(wake) = wake.upgrade() { wake.notify(); true } else { false }
        });
    }
    pub fn serial_lease_remaining_ms(&self, connection: &str, now: u64) -> Option<u64> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.sessions.values().filter(|session| session.connection == connection && session.transport == SourceTransport::Usb)
            .map(|session| {
                let lease = if preparing_panel(session) { PANEL_PREPARATION_LEASE_MS } else { LEASE_MS };
                lease.saturating_sub(now.max(inner.last_now).saturating_sub(session.last_seen))
            }).min()
    }

    pub fn serial_panel_preparing(&self, companion: &str, connection: &str) -> bool {
        let inner=self.inner.lock().unwrap_or_else(|p|p.into_inner());
        inner.sessions.values().any(|session| session.transport == SourceTransport::Usb
            && session.connection == connection && session.companion_id == companion && preparing_panel(session)
            && inner.record.instances.iter().any(|assignment|assignment.instance_id == session.token.source_id
                && assignment.companion_id == companion && assignment.publication_hash == session.token.publication_hash))
    }
    /// Only nonce-verified local serial status may enter here. Session and
    /// assignment comparisons discard delayed reports from a previous switch.
    pub fn record_serial_panel_operation(&self, companion: &str, session_id: &str, generation: &str, operation: &Value) -> Result<(), String> {
        {
            let mut inner = self.mutation();
            let session = inner.sessions.get(session_id).ok_or("Obsolete serial panel operation.")?;
            ensure(session.transport == SourceTransport::Usb && session.companion_id == companion
                && session.token.generation.to_string() == generation
                && inner.record.instances.iter().any(|a|a.instance_id == session.token.source_id && a.publication_hash == session.token.publication_hash), "Serial panel operation identity changed.")?;
            let operation = operation_for_session(&json!({"operation":operation}), session)?.unwrap();
            let session = inner.sessions.get_mut(session_id).unwrap();
            if session.operation.as_ref() != Some(&operation) {
                session.operation = Some(operation);
                self.notify_presence();
            }
        }
        self.notify_panel_operations();
        Ok(())
    }
    fn handle_native_wire(&self, frame: Value, connection_id: &str, now_ms: u64, transport: SourceTransport) -> Value {
        let result = self.wire(&frame, connection_id, now_ms, transport);
        if result.is_ok() && (frame.get("operation").is_some()
            || matches!(frame["type"].as_str(), Some("image-chunk" | "close" | "cancel"))) {
            self.notify_panel_operations();
        }
        if result.is_ok() && matches!(frame["type"].as_str(), Some("auth" | "open" | "baseline")) {
            self.notify_presence();
        }
        match result {
            Ok(value) => value,
            Err(error) => json!({"ok":false,"type":"error","error":error}),
        }
    }
    fn wire(&self, frame: &Value, connection_id: &str, now: u64, transport: SourceTransport) -> Result<Value, String> {
        ensure(
            id(connection_id)
                && serde_json::to_vec(frame)
                    .map_err(|_| "Invalid frame.")?
                    .len()
                    <= FRAME_BYTES,
            "Frame exceeds budget.",
        )?;
        if let Some(version) = frame.get("version") {
            ensure(version == 1, "Unsupported protocol version.")?;
        }
        let mut inner = self.mutation();
        let now = now.max(inner.last_now).max(self.now_ms());
        self.expire(&mut inner, now)?;
        match field(frame, "type")? {
            "pair-code" => {
                exact(frame, &["type", "message"], &["version"])?;
                let offer = inner
                    .code_offer
                    .as_mut()
                    .ok_or("Start pairing in Cockpit.")?;
                ensure(
                    offer.expires > now && offer.attempts < 5,
                    "Pairing code expired or attempt limit reached. Start again in Cockpit.",
                )?;
                offer.attempts += 1;
                crate::pairing_code::respond(&offer.code, field(frame, "message")?, &offer.payload)
            }
            "pair" => {
                exact(
                    frame,
                    &["type", "secret", "companionId", "name"],
                    &["version","replaceToken","approvalInReply"],
                )?;
                let approval_in_reply = match frame.get("approvalInReply") {
                    Some(value) => value.as_bool().ok_or("Invalid pairing approval reply option.")?,
                    None => false,
                };
                let secret = field(frame, "secret")?;
                let companion = field(frame, "companionId")?;
                let name = field(frame, "name")?;
                ensure(
                    secret_valid(secret)
                        && id(companion)
                        && label(name)
                        && inner.pending.len() < 16,
                    "Invalid pairing request/budget.",
                )?;
                let offer = inner
                    .offer
                    .as_ref()
                    .ok_or("Open a fresh pairing offer on Cockpit.")?;
                ensure(
                    !offer.consumed
                        && offer.expires > now
                        && equal_hash(&offer.secret_hash, &hash(secret.as_bytes())),
                    "Pairing offer is invalid, consumed or expired.",
                )?;
                let browser_offer=offer.kind=="browser";
                let provision_request = if let Some(provision) = &offer.provision {
                    ensure(
                        provision.companion_id == companion && provision.name == name
                            && inner.record.credentials.iter().any(|credential| {
                                credential.companion_id == companion && credential.kind == "esp32"
                                    && credential.token_hash == provision.credential_hash
                            }),
                        "The approved USB companion changed before pairing.",
                    )?;
                    Some((provision.request_id.clone(), provision.authorize.clone()))
                } else { None };
                let replace=if let Some(value)=frame.get("replaceToken"){
                    let token=value.as_str().ok_or("Invalid replacement credential.")?;
                    ensure(secret_valid(token)&&browser_offer,"Replacement requires a browser pairing offer.")?;
                    let digest=hash(token.as_bytes());
                    let old=inner.record.credentials.iter().find(|c|equal_hash(&c.token_hash,&digest));
                    if let Some(old)=old{ensure(old.kind=="browser","Only this browser pairing may be replaced.")?;}
                    old.map(|c|c.companion_id.clone())
                }else{None};
                if let Some(old)=replace{self.revoke_inner(&mut inner,&old)?;}
                let offer=inner.offer.as_mut().ok_or("Pairing offer is unavailable.")?;
                offer.consumed = true;
                let auto_approve = offer.auto_approve;
                let pending = Pending {
                    offer_id: offer.id.clone(),
                    kind: offer.kind.clone(),
                    companion_id: companion.into(),
                    name: name.into(),
                    secret_hash: offer.secret_hash.clone(),
                    expires: offer.expires,
                    token: None,
                };
                let (request_id, authorization) = match provision_request {
                    Some((id, authorize)) => (id, Some(authorize)),
                    None => (uuid::Uuid::new_v4().to_string(), None),
                };
                inner.pending.insert(request_id.clone(), pending);
                self.notify_presence();
                if auto_approve {
                    let native = authorization.is_some();
                    let mut approve = || self.approve_pending(&mut inner, &request_id, Some(companion)).map(|_| ());
                    let result = if let Some(authorize) = authorization { authorize(&mut approve) } else { approve() };
                    if let Err(error) = result {
                        if native { inner.pending.remove(&request_id); }
                        return Err(error);
                    }
                    inner.code_offer = None;
                }
                if approval_in_reply {
                    return Ok(pairing_reply(&inner, &request_id, &inner.pending[&request_id]));
                }
                Ok(json!({"ok":true,"type":"pair-pending","requestId":request_id}))
            }
            "pair-status" => {
                exact(frame, &["type", "requestId", "secret"], &["version"])?;
                let request_id = field(frame, "requestId")?;
                let p = inner
                    .pending
                    .get(request_id)
                    .ok_or("Pairing request expired or missing.")?;
                let secret = field(frame, "secret")?;
                ensure(
                    secret_valid(secret) && equal_hash(&p.secret_hash, &hash(secret.as_bytes())),
                    "Pairing request owner mismatch.",
                )?;
                Ok(pairing_reply(&inner, request_id, p))
            }
            "ping" => {
                exact(frame, &["type"], &["version"])?;
                ensure(inner.connections.contains_key(connection_id), "Authenticate this companion first.")?;
                Ok(json!({"ok":true,"type":"pong"}))
            }
            "presence" => {
                exact(frame, &["type"], &["version", "display"])?;
                let companion = inner
                    .connections
                    .get(connection_id)
                    .ok_or("Authenticate this companion first.")?
                    .clone();
                let report=display::validate_report(frame.get("display"),&inner,&companion)?;
                if inner.display_reports.get(connection_id) != report.as_ref() {
                    if let Some(report) = report {
                        inner.display_reports.insert(connection_id.to_owned(), report);
                    } else {
                        inner.display_reports.remove(connection_id);
                    }
                    self.notify_presence();
                }
                Ok(
                    json!({"ok":true,"type":"presence","assignments":inner.record.instances.iter().filter(|a| a.companion_id==companion).map(|a|json!({"instanceId":a.instance_id,"publicationHash":a.publication_hash,"name":a.definition.name})).collect::<Vec<_>>()}),
                )
            }
            "auth" => {
                exact(frame, &["type", "token"], &["version","renderProfile"])?;
                ensure(
                    inner.connections.contains_key(connection_id)
                        || inner.connections.len() < MAX_CLIENTS * 2,
                    "Connected client budget exhausted.",
                )?;
                let token = field(frame, "token")?;
                ensure(secret_valid(token), "Invalid installation credential.")?;
                let digest = hash(token.as_bytes());
                let credential = inner
                    .record
                    .credentials
                    .iter()
                    .find(|c| equal_hash(&c.token_hash, &digest))
                    .ok_or("Installation credential is invalid or revoked.")?;
                let companion = credential.companion_id.clone();
                let render_profile=if let Some(profile)=frame.get("renderProfile"){
                    Some(crate::render_profile::validate(profile)?)
                }else{None};
                ensure(
                    inner.connections.values().any(|c| c == &companion)
                        || inner.connections.values().collect::<BTreeSet<_>>().len() < MAX_CLIENTS,
                    "Connected companion budget exhausted.",
                )?;
                ensure(
                    inner
                        .connections
                        .values()
                        .filter(|c| *c == &companion)
                        .count()
                        < 2,
                    "This installation already uses its two connection slots.",
                )?;
                ensure(
                    !inner.connections.contains_key(connection_id),
                    "Connection is already authenticated.",
                )?;
                inner
                    .connections
                    .insert(connection_id.into(), companion.clone());
                inner.display_reports.remove(connection_id);
                if let Some(profile)=render_profile{inner.render_profiles.insert(connection_id.into(),profile);}
                Ok(
                    json!({"ok":true,"type":"authenticated","hostId":inner.record.host_id,"companionId":companion,"assignments":inner.record.instances.iter().filter(|a|a.companion_id==companion).map(|a|json!({"instanceId":a.instance_id,"publicationHash":a.publication_hash,"name":a.definition.name})).collect::<Vec<_>>()}),
                )
            }
            _ => {
                let companion = inner
                    .connections
                    .get(connection_id)
                    .cloned()
                    .ok_or("Authenticate this connection first.")?;
                ensure(
                    inner
                        .record
                        .credentials
                        .iter()
                        .any(|c| c.companion_id == companion),
                    "Installation was revoked.",
                )?;
                if frame["type"] == "open" {
                    exact(
                        frame,
                        &["type", "instanceId"],
                        &["version", "publicationHash", "takeover", "externalImages", "widgetCapabilities", "haveAssets"],
                    )?;
                    let instance = field(frame, "instanceId")?;
                    let assignment = inner
                        .record
                        .instances
                        .iter()
                        .find(|a| a.instance_id == instance && a.companion_id == companion)
                        .cloned()
                        .ok_or("This installation is not assigned that controller instance.")?;
                    if let Some(hash) = frame.get("publicationHash") {
                        ensure(
                            hash.as_str() == Some(assignment.publication_hash.as_str()),
                            "Assigned publication revision mismatch.",
                        )?;
                    }
                    if let Some(takeover) = frame.get("takeover") {
                        ensure(
                            takeover.is_boolean(),
                            "Takeover must be an explicit boolean.",
                        )?;
                    }
                    ensure(!inner.sessions.values().any(|s|s.token.source_id==instance),"Instance already has a writer; an operator must disconnect/take over first.")?;
                    ensure(
                        !inner
                            .sessions
                            .values()
                            .any(|s| s.connection == connection_id),
                        "Close the current panel before opening another.",
                    )?;
                    ensure(
                        inner.sessions.len() < MAX_CLIENTS
                            && inner.used_sessions.len() < MAX_SESSIONS,
                        "Session identity budget exhausted.",
                    )?;
                    let p=inner.publications.get(&assignment.publication_hash).ok_or("Assigned publication is unavailable; republish its immutable revision.")?.clone();
                    let document:Value=serde_json::from_str(&p.canonical_document).map_err(|_|"Invalid retained publication.")?;
                    let compiled=document["schemaVersion"]==4;
                    let cached_assets=if compiled{
                        ensure(!inner.record.credentials.iter().any(|credential|credential.companion_id==companion&&credential.kind=="esp32"),"Compiled widgets are currently supported by browser companions only.")?;
                        let capabilities=frame.get("widgetCapabilities").ok_or("This compiled panel requires widget capability negotiation.")?;
                        crate::publication::compiled::check_capabilities(&p,capabilities)?;
                        ensure(frame["externalImages"]!=true,"Compiled pixels must use the validated asset closure.")?;
                        Some(if let Some(have)=frame.get("haveAssets"){crate::publication::compiled::cached_payloads(&p,have)?}else{p.assets.clone()})
                    }else{
                        if let Some(capabilities)=frame.get("widgetCapabilities"){crate::publication::compiled::validate_capabilities(capabilities)?;}
                        ensure(frame.get("haveAssets").is_none(),"Asset cache negotiation requires a compiled panel.")?;
                        None
                    };
                    // Bound this exact connection, not another connection's or
                    // an offline cached renderer. No profile grants authority.
                    let profile=if compiled{None}else{Self::connection_render_profile(&inner,&companion)?};
                    if let Some(profile)=profile{
                        if let Some(issue)=crate::render_profile::check_document(&document,&profile)?.first(){return Err(issue.message.clone());}
                    }else if !compiled&&inner.record.credentials.iter().any(|credential|credential.companion_id==companion&&credential.kind=="esp32"){
                        ensure(!document["presentation"]["widgets"].as_array().is_some_and(|widgets|widgets.iter().any(|widget|widget["kind"]=="component"))
                            && !document["presentation"]["groups"].as_array().is_some_and(|groups|!groups.is_empty()),
                            "This ESP32 connection has not reported a compatible widget renderer. Update its firmware and reconnect.")?;
                    }
                    let session_id = uuid::Uuid::new_v4().to_string();
                    ensure(
                        inner.used_sessions.insert(session_id.clone()),
                        "Session identity collision.",
                    )?;
                    let client_id = uuid::Uuid::new_v4().to_string();
                    inner.sessions.insert(
                        session_id.clone(),
                        Session {
                            transport,
                            connection: connection_id.into(),
                            client_id: client_id.clone(),
                            companion_id: companion.clone(),
                            token: SourceToken {
                                source_id: instance.into(),
                                session_id: session_id.clone(),
                                generation: 1,
                                publication_hash: p.publication_hash.clone(),
                            },
                            armed: false,
                            baseline_pending: true,
                            exhausted: false,
                            sequence: 0,
                            heartbeat: 0,
                            panel_error: false,
                            operation: None,
                            last_seen: now,
                            #[cfg(all(debug_assertions, feature = "reactive-qualification"))]
                            lease_evidence: Default::default(),
                            batches: VecDeque::new(),
                            values: BTreeMap::new(),
                            feedback_cursor: Default::default(),
                            feedback_wake: None,
                            feedback_stream_resync: None,
                        },
                    );
                    let mut publication=serde_json::to_value(&p).map_err(|e|e.to_string())?;
                    if let Some(assets)=cached_assets{publication["assets"]=json!(assets);}
                    else if frame["externalImages"]==true{publication["assets"]=json!([]);}
                    return Ok(
                        json!({"ok":true,"type":"session-open","hostId":inner.record.host_id,"companionId":companion,"controllerInstanceId":instance,"clientId":client_id,"sessionId":session_id,"generation":"1","publicationHash":p.publication_hash,"publication":publication}),
                    );
                }
                if frame["type"]=="image-chunk" {
                    exact(frame,&["type","sessionId","clientId","generation","publicationHash","widgetId","width","height","offset"],&["version","operation","layerId"])?;
                    let session=inner.sessions.get_mut(field(frame,"sessionId")?).ok_or("Unknown session.")?;
                    ensure(session.connection==connection_id && session.companion_id==companion && frame["clientId"]==session.client_id && frame["generation"]==session.token.generation.to_string() && frame["publicationHash"]==session.token.publication_hash && !session.armed,"Image transfer requires the current disarmed session.")?;
                    if let Some(operation) = operation_for_session(frame, session)? {
                        if session.operation.as_ref() != Some(&operation) {
                            session.operation = Some(operation);
                            self.notify_presence();
                        }
                    }
                    session.last_seen=now;
                    let hash=session.token.publication_hash.clone();
                    let p=inner.publications.get(&hash).ok_or("Publication unavailable.")?;
                    let layer=frame.get("layerId").map(|value|value.as_str().ok_or("Invalid layer ID.")).transpose()?;
                    let widget=field(frame,"widgetId")?;
                    let width=frame["width"].as_u64().filter(|n|*n<=800).ok_or("Invalid width.")? as u32;
                    let height=frame["height"].as_u64().filter(|n|*n<=800).ok_or("Invalid height.")? as u32;
                    let offset=frame["offset"].as_u64().filter(|n|*n<4*1024*1024).ok_or("Invalid offset.")? as usize;
                    return if layer.is_some(){p.image_layer_chunk(widget,layer,width,height,offset)}else{p.image_chunk(widget,width,height,offset)};
                }
                let mut reply =
                    self.session_frame(&mut inner, frame, connection_id, &companion, now)?;
                if reply["type"] != "closed" {
                    self.attach_feedback(&mut inner, frame, &mut reply, now)?;
                }
                Ok(reply)
            }
        }
    }
    fn session_frame(
        &self,
        inner: &mut Inner,
        frame: &Value,
        connection: &str,
        companion: &str,
        now: u64,
    ) -> Result<Value, String> {
        let session_id = field(frame, "sessionId")?;
        let generation = counter(&frame["generation"])?;
        let session = inner
            .sessions
            .get(session_id)
            .ok_or("Session is obsolete; explicitly reconnect.")?
            .clone();
        ensure(
            session.connection == connection
                && session.companion_id == companion
                && session.token.generation == generation
                && Some(session.client_id.as_str()) == frame["clientId"].as_str()
                && Some(session.token.publication_hash.as_str())
                    == frame["publicationHash"].as_str(),
            "Stale or unauthorized session identity.",
        )?;
        ensure(frame["version"] == 1, "Unsupported protocol version.")?;
        let reply = |seq: Value, kind: &str| json!({"ok":true,"type":kind,"clientId":session.client_id,"sessionId":session_id,"generation":generation.to_string(),"publicationHash":session.token.publication_hash,"sequence":seq,"ackStage":"source-accepted","submitted":false});
        if frame["type"] == "feedback-resync" {
            exact(
                frame,
                &[
                    "version",
                    "type",
                    "clientId",
                    "sessionId",
                    "generation",
                    "publicationHash",
                    "sequence",
                ],
                &[],
            )?;
            let sequence = counter(&frame["sequence"])?;
            let session = inner.sessions.get_mut(session_id).unwrap();
            session.feedback_cursor = Default::default();
            if session.feedback_stream_resync.is_some() {
                session.feedback_stream_resync = Some(sequence);
                if let Some(wake) = session.feedback_wake.as_ref().and_then(|wake| wake.upgrade()) { wake.notify(); }
            }
            return Ok(reply(frame["sequence"].clone(), "feedback-resync"));
        }
        if frame["type"] == "close" || frame["type"] == "cancel" {
            exact(
                frame,
                &[
                    "version",
                    "type",
                    "clientId",
                    "sessionId",
                    "generation",
                    "publicationHash",
                ],
                &["reason"],
            )?;
            self.disarm(inner, session_id, "remote-close", true);
            return Ok(reply(Value::Null, "closed"));
        }
        let p = inner
            .publications
            .get(&session.token.publication_hash)
            .ok_or("Publication unavailable.")?
            .clone();
        if frame["type"] == "heartbeat" {
            exact(
                frame,
                &[
                    "version",
                    "type",
                    "clientId",
                    "sessionId",
                    "generation",
                    "publicationHash",
                    "sequence",
                ],
                &["panelError", "operation"],
            )?;
            ensure(frame.get("panelError").is_none_or(Value::is_boolean),"Invalid panel error status.")?;
            ensure(frame["panelError"]!=true || !session.armed,"Disarm inputs before reporting a panel error.")?;
            let operation = operation_for_session(frame, &session)?;
            let seq = counter(&frame["sequence"])?;
            ensure(seq > session.heartbeat, "Stale heartbeat sequence.")?;
            if seq == u64::MAX {
                self.disarm(inner, session_id, "counter-exhausted", true);
                return Err("Heartbeat counter exhausted; reconnect.".into());
            }
            if session.armed {
                if let Err(error) = self.sink.heartbeat(&session.token) {
                    self.disarm(inner, session_id, "source-rejected", false);
                    return Err(error);
                }
            }
            let s = inner.sessions.get_mut(session_id).unwrap();
            let panel_error = frame["panelError"] == true;
            let changed = s.panel_error != panel_error
                || operation.as_ref().is_some_and(|operation| s.operation.as_ref() != Some(operation));
            if let Some(operation) = operation { s.operation = Some(operation); }
            s.heartbeat = seq;
            s.panel_error = panel_error;
            if panel_error {
                if let Some(wake) = s.feedback_wake.take().and_then(|wake| wake.upgrade()) { wake.notify(); }
            }
            #[cfg(all(debug_assertions, feature = "reactive-qualification"))]
            s.note_input_renewal(now);
            s.last_seen = now;
            if changed { self.notify_presence(); }
            return Ok(reply(frame["sequence"].clone(), "ack"));
        }
        if frame["type"] == "baseline" {
            ensure(!session.panel_error,"Repair the panel before arming inputs.")?;
            exact(
                frame,
                &[
                    "version",
                    "type",
                    "clientId",
                    "sessionId",
                    "generation",
                    "publicationHash",
                    "sequence",
                    "values",
                ],
                &["operation"],
            )?;
            let operation = operation_for_session(frame, &session)?;
            ensure(
                counter(&frame["sequence"])? == 0 && !session.armed && !session.exhausted,
                "Baseline requires a disarmed session and sequence zero.",
            )?;
            let values: BTreeMap<String, InputValue> =
                serde_json::from_value(frame["values"].clone())
                    .map_err(|_| "Invalid baseline values.")?;
            ensure(
                values.len() == p.controls.len()
                    && p.controls
                        .iter()
                        .all(|c| values.get(&c.id) == Some(&c.fallback())),
                "Baseline must contain every control at its declared fallback.",
            )?;
            let changes: Vec<_> = values
                .iter()
                .map(|(id, value)| SourceChange {
                    control_id: id.clone(),
                    value: value.clone(),
                })
                .collect();
            if let Err(error) = self.sink.baseline(&session.token, 0, &changes) {
                self.disarm(inner, session_id, "source-rejected", false);
                return Err(error);
            }
            let s = inner.sessions.get_mut(session_id).unwrap();
            if let Some(operation) = operation { s.operation = Some(operation); }
            s.armed = true;
            s.baseline_pending = false;
            s.values = values;
            s.sequence = 0;
            #[cfg(all(debug_assertions, feature = "reactive-qualification"))]
            {
                s.lease_evidence = Default::default();
            }
            s.last_seen = now;
            self.notify_presence();
            return Ok(reply(json!("0"), "ack"));
        }
        if frame["type"] != "input" {
            return Err("Unknown companion protocol message.".into());
        }
        let input = (|| {
            exact(
                frame,
                &[
                    "version",
                    "type",
                    "clientId",
                    "sessionId",
                    "generation",
                    "publicationHash",
                    "sequence",
                    "changes",
                ],
                &[],
            )?;
            let seq = counter(&frame["sequence"])?;
            let changes: Vec<SourceChange> = serde_json::from_value(frame["changes"].clone())
                .map_err(|_| "Invalid input changes.")?;
            ensure(
                !changes.is_empty()
                    && changes.len() <= 64
                    && changes.iter().all(|change| {
                        p.controls
                            .iter()
                            .any(|c| c.id == change.control_id && c.accepts(&change.value))
                    }),
                "Unknown control or invalid input value.",
            )?;
            Ok::<_, String>((seq, changes))
        })();
        let (seq, changes) = match input {
            Ok(v) => v,
            Err(error) => {
                self.disarm(inner, session_id, "invalid-input", false);
                return Err(error);
            }
        };
        ensure(
            session.armed,
            "Fresh neutral baseline required before input.",
        )?;
        ensure(seq > session.sequence, "Stale input sequence.")?;
        if seq == u64::MAX || seq != session.sequence + 1 {
            self.disarm(inner, session_id, "sequence-gap", false);
            return Err("Input gap/exhaustion; fresh generation and baseline required.".into());
        }
        let s = inner.sessions.get_mut(session_id).unwrap();
        while s
            .batches
            .front()
            .is_some_and(|t| now.saturating_sub(*t) >= 1000)
        {
            s.batches.pop_front();
        }
        if s.batches.len() >= 120 {
            self.disarm(inner, session_id, "rate-limit", false);
            return Err("Input rate exceeded; fresh generation and baseline required.".into());
        }
        if let Err(error) = self.sink.changes(&session.token, seq, &changes) {
            self.disarm(inner, session_id, "source-rejected", false);
            return Err(error);
        }
        let s = inner.sessions.get_mut(session_id).unwrap();
        for c in changes {
            s.values.insert(c.control_id, c.value);
        }
        s.batches.push_back(now);
        s.sequence = seq;
        #[cfg(all(debug_assertions, feature = "reactive-qualification"))]
        s.note_input_renewal(now);
        s.last_seen = now;
        Ok(reply(frame["sequence"].clone(), "ack"))
    }
}

#[path = "profile.rs"]
pub mod profile;

#[path = "hub_assignments.rs"]
mod assignments_api;
#[path = "hub_feedback.rs"]
mod feedback_api;
#[path = "feedback_subscription.rs"]
mod feedback_subscription;
pub use feedback_subscription::{AssignmentSubscription, FeedbackSubscription};
#[path = "pairing_subscription.rs"]
mod pairing_subscription;
pub use pairing_subscription::PairingSubscription;
