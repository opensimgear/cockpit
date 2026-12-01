//! Bounded, owner-scoped designer preview sessions and their WebView task queue.
use serde_json::{json, Map, Value};
use std::{
    collections::{HashMap, VecDeque},
    io::{self, Write},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    time::{Duration, Instant},
};

const MAX_SESSIONS: usize = 8;
const MAX_SESSIONS_PER_OWNER: usize = 2;
const MAX_QUEUED_TASKS: usize = 8;
const MAX_ARTIFACT_BYTES: usize = 32 * 1024 * 1024;
const MAX_RETAINED_ARTIFACT_BYTES: usize = 64 * 1024 * 1024;
const MAX_EVENTS_BYTES: usize = 256 * 1024;
const MAX_RESULT_BYTES: usize = 1024 * 1024;
const MAX_PAGE_ID_BYTES: usize = 128;
const MAX_ADVANCE_MS: u64 = 10_000;
const RPC_TIMEOUT: Duration = Duration::from_secs(12);
const SESSION_TTL: Duration = Duration::from_secs(2 * 60);
const MAX_ERROR_BYTES: usize = 1024;
const MAX_TOMBSTONES: usize = 32;

#[derive(Default)]
pub(crate) struct TrySessions {
    inner: Mutex<Inner>,
    ready: Condvar,
}

#[derive(Default)]
struct Inner {
    sessions: HashMap<String, Session>,
    tombstones: VecDeque<Tombstone>,
    tasks: HashMap<String, Task>,
    queue: VecDeque<String>,
    retained_artifact_bytes: usize,
    shutdown: bool,
}

struct Session {
    owner: String,
    artifact: Arc<Value>,
    artifact_bytes: usize,
    page_id: Option<String>,
    snapshot: Option<Value>,
    sequence: u64,
    elapsed_ms: u64,
    phase: SessionPhase,
    touched: Instant,
}

struct Tombstone {
    id: String,
    owner: String,
    touched: Instant,
}

enum SessionPhase {
    Beginning(String),
    Ready,
    Stepping(String),
}

struct Task {
    owner: String,
    try_id: String,
    kind: TaskKind,
    artifact: Arc<Value>,
    snapshot: Option<Value>,
    events: Option<Value>,
    advance_ms: u64,
    deadline: Instant,
    taken: bool,
    response: Option<Result<Value, String>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TaskKind {
    Begin,
    Step,
}

impl TaskKind {
    fn label(self) -> &'static str {
        match self {
            Self::Begin => "begin",
            Self::Step => "step",
        }
    }
}

mod queue;

impl TrySessions {
    pub(crate) fn begin<G>(
        &self,
        owner: &str,
        artifact: Arc<Value>,
        page_id: Option<&str>,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let artifact_bytes = encoded_len(&artifact)?;
        if artifact_bytes > MAX_ARTIFACT_BYTES {
            return Err("The designer preview artifact exceeds 32 MiB.".into());
        }
        let page_id = page_id.map(str::to_owned);
        if page_id
            .as_ref()
            .is_some_and(|id| id.len() > MAX_PAGE_ID_BYTES)
        {
            return Err("The designer preview page ID is too long.".into());
        }
        let admission = authorize()?;

        let try_id = uuid::Uuid::new_v4().to_string();
        let task_id = uuid::Uuid::new_v4().to_string();
        let mut inner = self.lock();
        Self::prune(&mut inner);
        if inner.shutdown {
            return Err("Designer preview sessions are shutting down.".into());
        }
        Self::admit(&inner, owner, artifact_bytes)?;
        inner.retained_artifact_bytes += artifact_bytes;
        inner.sessions.insert(
            try_id.clone(),
            Session {
                owner: owner.to_owned(),
                artifact: artifact.clone(),
                artifact_bytes,
                page_id,
                snapshot: None,
                sequence: 0,
                elapsed_ms: 0,
                phase: SessionPhase::Beginning(task_id.clone()),
                touched: Instant::now(),
            },
        );
        inner.tasks.insert(
            task_id.clone(),
            Task {
                owner: owner.to_owned(),
                try_id: try_id.clone(),
                kind: TaskKind::Begin,
                artifact,
                snapshot: None,
                events: None,
                advance_ms: 0,
                deadline: Instant::now() + RPC_TIMEOUT,
                taken: false,
                response: None,
            },
        );
        inner.queue.push_back(task_id.clone());
        self.ready.notify_one();
        drop(inner);
        drop(admission);

        let result = self.await_task(&task_id)?;
        let mut response = object_result(result)?;
        response.insert("tryId".into(), Value::String(try_id));
        response.insert("state".into(), Value::String("ready".into()));
        response.insert("sequence".into(), Value::from(0));
        Ok(Value::Object(response))
    }

    pub(crate) fn step<G>(
        &self,
        owner: &str,
        id: &str,
        expected_sequence: u64,
        events: Value,
        advance_ms: u64,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let events_bytes = encoded_len(&events)?;
        if events_bytes > MAX_EVENTS_BYTES {
            return Err("Designer preview events exceed 256 KiB.".into());
        }
        if advance_ms > MAX_ADVANCE_MS {
            return Err("Designer preview time advance exceeds 10 seconds.".into());
        }
        let admission = authorize()?;

        let task_id = uuid::Uuid::new_v4().to_string();
        let mut inner = self.lock();
        Self::prune(&mut inner);
        if inner.shutdown {
            return Err("Designer preview sessions are shutting down.".into());
        }
        Self::admit_task(&inner)?;
        let session = inner
            .sessions
            .get_mut(id)
            .filter(|session| session.owner == owner)
            .ok_or_else(|| "Designer preview session expired.".to_owned())?;
        if !matches!(session.phase, SessionPhase::Ready) {
            return Err(match session.phase {
                SessionPhase::Beginning(_) => "Designer preview session is still starting.".into(),
                SessionPhase::Stepping(_) => "A designer preview step is already pending.".into(),
                SessionPhase::Ready => unreachable!(),
            });
        }
        if expected_sequence != session.sequence {
            return Err("Designer preview sequence is stale.".into());
        }
        session
            .sequence
            .checked_add(1)
            .ok_or_else(|| "Designer preview sequence is exhausted.".to_owned())?;
        session
            .elapsed_ms
            .checked_add(advance_ms)
            .filter(|value| *value <= MAX_ADVANCE_MS)
            .ok_or_else(|| {
                "Designer preview session exceeded 10 seconds of simulated time.".to_owned()
            })?;
        let snapshot = session
            .snapshot
            .clone()
            .ok_or_else(|| "Designer preview session has no snapshot.".to_owned())?;
        session.phase = SessionPhase::Stepping(task_id.clone());
        session.touched = Instant::now();
        let artifact = session.artifact.clone();
        inner.tasks.insert(
            task_id.clone(),
            Task {
                owner: owner.to_owned(),
                try_id: id.to_owned(),
                kind: TaskKind::Step,
                artifact,
                snapshot: Some(snapshot),
                events: Some(events),
                advance_ms,
                deadline: Instant::now() + RPC_TIMEOUT,
                taken: false,
                response: None,
            },
        );
        inner.queue.push_back(task_id.clone());
        self.ready.notify_one();
        drop(inner);
        drop(admission);

        let result = self.await_task(&task_id)?;
        let mut response = object_result(result)?;
        response.insert("tryId".into(), Value::String(id.to_owned()));
        let sequence = response
            .remove("sequence")
            .and_then(|value| value.as_u64())
            .ok_or_else(|| "Designer preview worker response omitted its sequence.".to_owned())?;
        response.insert("sequence".into(), Value::from(sequence));
        Ok(Value::Object(response))
    }

    pub(crate) fn end(&self, owner: &str, id: &str) -> Result<Value, String> {
        let mut inner = self.lock();
        Self::prune(&mut inner);
        let pending_id = if let Some(session) = inner
            .sessions
            .get(id)
            .filter(|session| session.owner == owner)
        {
            match &session.phase {
                SessionPhase::Beginning(task_id) | SessionPhase::Stepping(task_id) => {
                    Some(task_id.clone())
                }
                SessionPhase::Ready => None,
            }
        } else if inner
            .tombstones
            .iter()
            .any(|entry| entry.id == id && entry.owner == owner)
        {
            return Ok(json!({"state":"already-ended"}));
        } else {
            return Err("Designer preview session expired.".into());
        };
        if let Some(task_id) = pending_id {
            Self::cancel_task(&mut inner, &task_id, "Designer preview session ended.");
        }
        Self::remove_session(&mut inner, id);
        if inner.tombstones.len() >= MAX_TOMBSTONES {
            inner.tombstones.pop_front();
        }
        inner.tombstones.push_back(Tombstone {
            id: id.to_owned(),
            owner: owner.to_owned(),
            touched: Instant::now(),
        });
        self.ready.notify_all();
        Ok(json!({"state":"ended"}))
    }

    fn admit(inner: &Inner, owner: &str, artifact_bytes: usize) -> Result<(), String> {
        Self::admit_task(inner)?;
        if inner.sessions.len() >= MAX_SESSIONS
            || inner
                .sessions
                .values()
                .filter(|session| session.owner == owner)
                .count()
                >= MAX_SESSIONS_PER_OWNER
        {
            return Err("Designer preview session capacity is full.".into());
        }
        if inner.retained_artifact_bytes.saturating_add(artifact_bytes)
            > MAX_RETAINED_ARTIFACT_BYTES
        {
            return Err("Designer preview artifact retention capacity is full.".into());
        }
        Ok(())
    }

    fn admit_task(inner: &Inner) -> Result<(), String> {
        if inner.tasks.len() >= MAX_QUEUED_TASKS {
            Err("Designer preview task queue is full.".into())
        } else {
            Ok(())
        }
    }

    fn cancel_task(inner: &mut Inner, task_id: &str, message: &str) {
        if let Some(task) = inner.tasks.get_mut(task_id) {
            task.response = Some(Err(message.into()));
            task.artifact = Arc::new(Value::Null);
        }
        inner.queue.retain(|id| id != task_id);
    }

    fn fail_locked(inner: &mut Inner, task_id: &str, message: String) {
        let Some(task) = inner.tasks.get(task_id) else {
            return;
        };
        let try_id = task.try_id.clone();
        let kind = task.kind;
        let outcome = inner
            .sessions
            .get(&try_id)
            .map(|session| match (&session.phase, kind) {
                (SessionPhase::Beginning(id), TaskKind::Begin) if id == task_id => 0,
                (SessionPhase::Stepping(id), TaskKind::Step) if id == task_id => 1,
                _ => 2,
            });
        match outcome {
            Some(0) => Self::remove_session(inner, &try_id),
            Some(1) => {
                if let Some(session) = inner.sessions.get_mut(&try_id) {
                    session.phase = SessionPhase::Ready;
                    session.touched = Instant::now();
                }
            }
            _ => {}
        }
        if let Some(task) = inner.tasks.get_mut(task_id) {
            task.response = Some(Err(message));
            task.artifact = Arc::new(Value::Null);
        }
    }

    fn timeout_task(inner: &mut Inner, task_id: &str) {
        let Some(task) = inner.tasks.remove(task_id) else {
            return;
        };
        inner.queue.retain(|id| id != task_id);
        let outcome =
            inner
                .sessions
                .get(&task.try_id)
                .map(|session| match (&session.phase, task.kind) {
                    (SessionPhase::Beginning(id), TaskKind::Begin) if id == task_id => 0,
                    (SessionPhase::Stepping(id), TaskKind::Step) if id == task_id => 1,
                    _ => 2,
                });
        match outcome {
            Some(0) => Self::remove_session(inner, &task.try_id),
            Some(1) => {
                if let Some(session) = inner.sessions.get_mut(&task.try_id) {
                    session.phase = SessionPhase::Ready;
                    session.touched = Instant::now();
                }
            }
            _ => {}
        }
    }

    fn remove_session(inner: &mut Inner, id: &str) {
        if let Some(session) = inner.sessions.remove(id) {
            inner.retained_artifact_bytes = inner
                .retained_artifact_bytes
                .saturating_sub(session.artifact_bytes);
        }
    }

    fn prune(inner: &mut Inner) {
        let expired = inner
            .sessions
            .iter()
            .filter(|(_, session)| Instant::now().duration_since(session.touched) >= SESSION_TTL)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in expired {
            Self::remove_session(inner, &id);
        }
        inner
            .tombstones
            .retain(|entry| Instant::now().duration_since(entry.touched) < SESSION_TTL);
        let expired_tasks = inner
            .tasks
            .iter()
            .filter(|(_, task)| task.deadline <= Instant::now())
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in expired_tasks {
            Self::timeout_task(inner, &id);
        }
        let tasks = &inner.tasks;
        inner.queue.retain(|id| tasks.contains_key(id));
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }
}

fn encoded_len(value: &Value) -> Result<usize, String> {
    struct Counter(usize);
    impl Write for Counter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0 = self.0.checked_add(bytes.len()).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "encoded length overflow")
            })?;
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut counter = Counter(0);
    serde_json::to_writer(&mut counter, value)
        .map(|()| counter.0)
        .map_err(|_| "Designer preview data could not be encoded.".into())
}

fn object_result(value: Value) -> Result<Map<String, Value>, String> {
    value
        .as_object()
        .cloned()
        .ok_or_else(|| "Designer preview worker result must be a JSON object.".into())
}

fn bounded_message(message: &str) -> String {
    let mut end = message.len().min(MAX_ERROR_BYTES);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end].to_owned()
}

#[cfg(test)]
#[path = "try_sessions/tests.rs"]
mod tests;
