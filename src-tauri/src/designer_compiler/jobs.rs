//! Bounded, owner-scoped lifecycle and artifact storage for designer compiles.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};
mod artifact_source;

const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_TARGET_BYTES: usize = 32 * 1024;
const MAX_JOBS_PER_OWNER: usize = 2;
const MAX_ACTIVE_JOBS: usize = 8;
const MAX_RETAINED_RECORDS: usize = 64;
const MAX_ARTIFACT_BYTES: usize = 32 * 1024 * 1024;
const CHUNK_BYTES: usize = 48 * 1024;
const TTL: Duration = Duration::from_secs(10 * 60);
const MAX_DIAGNOSTICS: usize = 256;
const MAX_DIAGNOSTIC_BYTES: usize = 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Queued,
    Running,
    Completed,
    Failed,
    Cancelled,
}

impl Phase {
    fn label(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Failed | Self::Cancelled)
    }
}

struct Job {
    id: String,
    owner: String,
    input: Value,
    target: Value,
    input_hash: String,
    target_hash: String,
    phase: Phase,
    created: Instant,
    completed: usize,
    total: usize,
    artifact_id: Option<String>,
    diagnostics: Vec<Value>,
    staging: Vec<u8>,
}

struct Artifact {
    id: String,
    owner: String,
    hash: String,
    bytes: Arc<[u8]>,
    resources: Value,
    fallbacks: Value,
    fallbacks_truncated: bool,
    created: Instant,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Job>,
    artifacts: Vec<Artifact>,
    queue: VecDeque<String>,
    retained_bytes: usize,
    shutdown: bool,
}

/// A single in-process compiler queue shared by MCP clients and the native host.
pub(crate) struct Jobs {
    inner: Mutex<Inner>,
    ready: Condvar,
}

impl Default for Jobs {
    fn default() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            ready: Condvar::new(),
        }
    }
}

impl Jobs {
    pub(crate) fn start(&self, owner: &str, input: Value, target: Value) -> Result<Value, String> {
        if owner.is_empty() || owner.len() > 256 {
            return Err("Invalid compile job owner.".into());
        }
        let input_bytes = serde_json::to_vec(&input).map_err(|_| "Cannot encode compile input.")?;
        let target_bytes =
            serde_json::to_vec(&target).map_err(|_| "Cannot encode compile target.")?;
        if input_bytes.is_empty() || input_bytes.len() > MAX_INPUT_BYTES {
            return Err("Compile input exceeds the 8 MiB limit.".into());
        }
        if target_bytes.len() > MAX_TARGET_BYTES {
            return Err("Compile target exceeds its size limit.".into());
        }
        let input_hash = digest(&input_bytes);
        let target_hash = digest(&target_bytes);
        let mut inner = self.lock();
        Self::prune(&mut inner);
        if inner.shutdown {
            return Err("Compiler job service is shutting down.".into());
        }
        let active = inner
            .jobs
            .iter()
            .filter(|job| !job.phase.terminal())
            .count();
        let owner_active = inner
            .jobs
            .iter()
            .filter(|job| job.owner == owner && !job.phase.terminal())
            .count();
        if owner_active >= MAX_JOBS_PER_OWNER || active >= MAX_ACTIVE_JOBS {
            return Err("Compile job capacity is occupied.".into());
        }
        if inner.jobs.len() >= MAX_RETAINED_RECORDS {
            return Err("Retained compile job capacity is occupied.".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        inner.jobs.push(Job {
            id: id.clone(),
            owner: owner.to_owned(),
            input,
            target,
            input_hash: input_hash.clone(),
            target_hash: target_hash.clone(),
            phase: Phase::Queued,
            created: Instant::now(),
            completed: 0,
            total: 0,
            artifact_id: None,
            diagnostics: Vec::new(),
            staging: Vec::new(),
        });
        inner.queue.push_back(id.clone());
        self.ready.notify_one();
        Ok(json!({"compileId":id,"inputHash":input_hash,"targetHash":target_hash,"state":"queued"}))
    }

    /// Blocks for the next job while `current` still identifies this worker generation.
    pub(crate) fn take_while(&self, current: impl Fn() -> bool) -> Option<Value> {
        let mut inner = self.lock();
        loop {
            Self::prune(&mut inner);
            if inner.shutdown || !current() {
                return None;
            }
            while let Some(id) = inner.queue.pop_front() {
                let Some(job) = inner.jobs.iter_mut().find(|job| job.id == id) else {
                    continue;
                };
                if job.phase != Phase::Queued {
                    continue;
                }
                job.phase = Phase::Running;
                return Some(json!({"compileId":job.id,"input":std::mem::take(&mut job.input),"target":std::mem::take(&mut job.target)}));
            }
            inner = self
                .ready
                .wait(inner)
                .unwrap_or_else(|error| error.into_inner());
            if !current() {
                return None;
            }
        }
    }
    pub(crate) fn status(&self, owner: &str, id: &str) -> Result<Value, String> {
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let job = inner
            .jobs
            .iter()
            .find(|job| job.owner == owner && job.id == id)
            .ok_or_else(|| {
                "Compile job is unknown, expired, or belongs to another owner.".to_owned()
            })?;
        let mut result = json!({
            "state":job.phase.label(), "completed":job.completed, "total":job.total,
            "inputHash":job.input_hash,"targetHash":job.target_hash,
            "diagnostics":job.diagnostics,
        });
        if job.phase == Phase::Completed {
            if let Some(artifact_id) = &job.artifact_id {
                let artifact = inner
                    .artifacts
                    .iter()
                    .find(|artifact| artifact.owner == owner && artifact.id == *artifact_id);
                if let Some(artifact) = artifact {
                    result["result"] = json!({"artifactId":artifact.id,"artifactHash":artifact.hash,"byteLength":artifact.bytes.len(),"resources":artifact.resources,"fallbacks":artifact.fallbacks,"fallbacksTruncated":artifact.fallbacks_truncated});
                }
            }
        }
        Ok(result)
    }
    pub(crate) fn cancel(&self, owner: &str, id: &str) -> Result<Value, String> {
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let Some(index) = inner
            .jobs
            .iter()
            .position(|job| job.owner == owner && job.id == id)
        else {
            return Err("Compile job is unknown, expired, or belongs to another owner.".into());
        };
        let phase = inner.jobs[index].phase;
        if phase.terminal() {
            return Ok(json!({"state":"already-terminal","terminalState":phase.label()}));
        }
        inner.retained_bytes = inner
            .retained_bytes
            .saturating_sub(inner.jobs[index].staging.len());
        let job = &mut inner.jobs[index];
        job.staging = Vec::new();
        job.input = Value::Null;
        job.target = Value::Null;
        job.phase = Phase::Cancelled;
        Ok(json!({"state":"cancelled"}))
    }
    pub(crate) fn read(
        &self,
        owner: &str,
        id: &str,
        expected_hash: &str,
        offset: usize,
    ) -> Result<Value, String> {
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let artifact = inner
            .artifacts
            .iter()
            .find(|artifact| artifact.owner == owner && artifact.id == id)
            .ok_or_else(|| {
                "Compiled artifact is unknown, expired, or belongs to another owner.".to_owned()
            })?;
        if artifact.hash != expected_hash {
            return Err("Compiled artifact hash does not match.".into());
        }
        if offset > artifact.bytes.len() {
            return Err("Compiled artifact offset is past the end.".into());
        }
        let end = offset.saturating_add(CHUNK_BYTES).min(artifact.bytes.len());
        Ok(json!({
            "hash":artifact.hash,"byteLength":artifact.bytes.len(),"offset":offset,
            "base64":STANDARD.encode(&artifact.bytes[offset..end]),
            "nextOffset":if end < artifact.bytes.len() {Some(end)} else {None},
        }))
    }
    pub(crate) fn progress(
        &self,
        id: &str,
        completed: usize,
        total: usize,
    ) -> Result<bool, String> {
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let job = inner
            .jobs
            .iter_mut()
            .find(|job| job.id == id)
            .ok_or_else(|| "Compile job expired.".to_owned())?;
        if job.phase == Phase::Cancelled {
            return Ok(false);
        }
        if job.phase != Phase::Running {
            return Err("Compile job is not running.".into());
        }
        if completed > total {
            return Err("Compile progress exceeds its total.".into());
        }
        job.completed = completed;
        job.total = total;
        Ok(true)
    }

    /// Appends one exact-offset worker chunk; `false` means cancellation won the race.
    pub(crate) fn append(&self, id: &str, offset: usize, base64: &str) -> Result<bool, String> {
        let bytes = STANDARD
            .decode(base64)
            .map_err(|_| "Invalid compiler artifact base64.")?;
        if bytes.is_empty() || bytes.len() > CHUNK_BYTES {
            return Err("Compiler artifact chunks must contain 1–48 KiB.".into());
        }
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let index = inner
            .jobs
            .iter()
            .position(|job| job.id == id)
            .ok_or_else(|| "Compile job expired.".to_owned())?;
        if inner.jobs[index].phase == Phase::Cancelled {
            return Ok(false);
        }
        if inner.jobs[index].phase != Phase::Running {
            return Err("Compile job is not running.".into());
        }
        if offset != inner.jobs[index].staging.len() {
            return Err("Compiler artifact offset is not the next acknowledged byte.".into());
        }
        if inner.retained_bytes.saturating_add(bytes.len()) > MAX_ARTIFACT_BYTES {
            return Err("Compiled artifact capacity is occupied.".into());
        }
        inner.jobs[index].staging.extend_from_slice(&bytes);
        inner.retained_bytes += bytes.len();
        Ok(true)
    }
    pub(crate) fn finish(&self, id: &str, summary: Value) -> Result<bool, String> {
        let resources = summary
            .get("resources")
            .filter(|value| value.is_object())
            .cloned()
            .ok_or_else(|| "Compile summary must include a resource object.".to_owned())?;
        let fallbacks = summary
            .get("fallbacks")
            .filter(|value| value.is_array() && value.as_array().unwrap().len() <= 64)
            .cloned()
            .ok_or_else(|| "Compile summary must include at most 64 fallbacks.".to_owned())?;
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let index = inner
            .jobs
            .iter()
            .position(|job| job.id == id)
            .ok_or_else(|| "Compile job expired.".to_owned())?;
        if inner.jobs[index].phase == Phase::Cancelled {
            return Ok(false);
        }
        if inner.jobs[index].phase != Phase::Running {
            return Err("Compile job is not running.".into());
        }
        if inner.jobs[index].staging.is_empty() {
            return Err("The designer compiler returned an empty artifact.".into());
        }
        let bytes = std::mem::take(&mut inner.jobs[index].staging);
        let artifact_hash = digest(&bytes);
        let artifact_id = uuid::Uuid::new_v4().to_string();
        let owner = inner.jobs[index].owner.clone();
        inner.artifacts.push(Artifact {
            id: artifact_id.clone(),
            owner,
            hash: artifact_hash,
            bytes: bytes.into(),
            resources,
            fallbacks,
            fallbacks_truncated: summary["fallbacksTruncated"] == true,
            created: Instant::now(),
        });
        inner.jobs[index].artifact_id = Some(artifact_id);
        inner.jobs[index].phase = Phase::Completed;
        Ok(true)
    }
    pub(crate) fn fail(&self, id: &str, message: &str) -> Result<bool, String> {
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let index = inner
            .jobs
            .iter()
            .position(|job| job.id == id)
            .ok_or_else(|| "Compile job expired.".to_owned())?;
        if inner.jobs[index].phase == Phase::Cancelled {
            return Ok(false);
        }
        if inner.jobs[index].phase.terminal() {
            return Ok(false);
        }
        let message = bounded_message(message);
        inner.retained_bytes = inner
            .retained_bytes
            .saturating_sub(inner.jobs[index].staging.len());
        inner.jobs[index].staging = Vec::new();
        if inner.jobs[index].diagnostics.len() < MAX_DIAGNOSTICS {
            inner.jobs[index]
                .diagnostics
                .push(json!({"severity":"error","message":message}));
        }
        inner.jobs[index].phase = Phase::Failed;
        Ok(true)
    }
    pub(crate) fn shutdown(&self) {
        let mut inner = self.lock();
        *inner = Inner { shutdown: true, ..Inner::default() };
        self.ready.notify_all();
    }
    pub(crate) fn fail_pending(&self, reason: &str) {
        let mut inner = self.lock();
        let message = bounded_message(reason);
        let mut released = 0usize;
        for job in &mut inner.jobs {
            if matches!(job.phase, Phase::Queued | Phase::Running) {
                released = released.saturating_add(job.staging.len());
                job.staging = Vec::new();
                job.input = Value::Null;
                job.target = Value::Null;
                job.phase = Phase::Failed;
                if job.diagnostics.len() < MAX_DIAGNOSTICS {
                    job.diagnostics
                        .push(json!({"severity":"error","message":message}));
                }
            }
        }
        inner.retained_bytes = inner.retained_bytes.saturating_sub(released);
        inner.queue.clear();
        self.ready.notify_all();
    }

    /// Revokes an owner's records and returns compile IDs that were still active.
    pub(crate) fn retire_owner(&self, owner: &str) -> Vec<String> {
        let mut inner = self.lock();
        let interrupted = inner
            .jobs
            .iter()
            .filter(|job| job.owner == owner && !job.phase.terminal())
            .map(|job| job.id.clone())
            .collect::<Vec<_>>();
        let mut released = 0usize;
        inner.jobs.retain(|job| {
            if job.owner == owner {
                released = released.saturating_add(job.staging.len());
                false
            } else {
                true
            }
        });
        inner.artifacts.retain(|artifact| {
            if artifact.owner == owner {
                released = released.saturating_add(artifact.bytes.len());
                false
            } else {
                true
            }
        });
        inner.retained_bytes = inner.retained_bytes.saturating_sub(released);
        inner.queue.retain(|id| !interrupted.contains(id));
        interrupted
    }
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }
    fn prune(inner: &mut Inner) {
        let now = Instant::now();
        let mut released = 0usize;
        inner.jobs.retain(|job| {
            if now.duration_since(job.created) >= TTL {
                released = released.saturating_add(job.staging.len());
                false
            } else {
                true
            }
        });
        inner.artifacts.retain(|artifact| {
            if now.duration_since(artifact.created) >= TTL {
                released = released.saturating_add(artifact.bytes.len());
                false
            } else {
                true
            }
        });
        inner.retained_bytes = inner.retained_bytes.saturating_sub(released);
        let retained_ids = inner
            .jobs
            .iter()
            .map(|job| job.id.as_str())
            .collect::<std::collections::HashSet<_>>();
        inner.queue.retain(|id| retained_ids.contains(id.as_str()));
    }
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

fn bounded_message(message: &str) -> String {
    let mut end = message.len().min(MAX_DIAGNOSTIC_BYTES);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end].to_owned()
}

#[cfg(test)]
#[path = "jobs/tests.rs"]
mod tests;
