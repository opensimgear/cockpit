use super::*;

const TRY_REPLY_BUDGET: usize = 46 * 1024;

pub(super) fn bounded_result(mut result: Value) -> Result<Value, String> {
    let mut bytes = encoded_len(&result)?;
    for (field, flag) in [
        ("trace", "traceTruncated"),
        ("regions", "regionsTruncated"),
        ("requestedOutputs", "outputsTruncated"),
    ] {
        if bytes <= TRY_REPLY_BUDGET {
            break;
        }
        let Some(items) = result.get_mut(field).and_then(Value::as_array_mut) else {
            continue;
        };
        let initial = items.len();
        while bytes > TRY_REPLY_BUDGET - 128 {
            let Some(item) = items.pop() else { break };
            bytes = bytes.saturating_sub(encoded_len(&item)? + usize::from(!items.is_empty()));
        }
        if items.len() < initial {
            result[flag] = Value::Bool(true);
            bytes = encoded_len(&result)?;
        }
    }
    if bytes > TRY_REPLY_BUDGET {
        return Err("The designer preview result cannot be retained for exact replay.".into());
    }
    Ok(result)
}

impl TrySessions {
    pub(crate) fn take_while(&self, current: impl Fn() -> bool) -> Option<Value> {
        let mut inner = self.lock();
        loop {
            Self::prune(&mut inner);
            if inner.shutdown || !current() {
                return None;
            }
            while let Some(task_id) = inner.queue.pop_front() {
                let Some(task) = inner.tasks.get_mut(&task_id) else {
                    continue;
                };
                if task.response.is_some() || task.deadline <= Instant::now() {
                    continue;
                }
                task.taken = true;
                let try_id = task.try_id.clone();
                let kind = task.kind;
                let artifact = task.artifact.clone();
                let snapshot = task.snapshot.clone();
                let events = task.events.clone();
                let advance_ms = task.advance_ms;
                let page_id = (kind == TaskKind::Begin)
                    .then(|| {
                        inner
                            .sessions
                            .get(&try_id)
                            .and_then(|session| session.page_id.clone())
                    })
                    .flatten();
                let mut value = json!({
                    "taskId": task_id,
                    "kind": kind.label(),
                    "artifact": artifact.as_ref(),
                });
                if let Some(page_id) = page_id {
                    value["pageId"] = Value::String(page_id);
                }
                if let Some(snapshot) = snapshot {
                    value["snapshot"] = snapshot;
                }
                if let Some(events) = events {
                    value["events"] = events;
                    value["advanceMs"] = Value::from(advance_ms);
                }
                return Some(value);
            }
            inner = self
                .ready
                .wait(inner)
                .unwrap_or_else(|error| error.into_inner());
        }
    }

    pub(crate) fn finish(
        &self,
        task_id: &str,
        snapshot: Value,
        result: Value,
    ) -> Result<bool, String> {
        let snapshot_bytes = encoded_len(&snapshot)?;
        let result_bytes = encoded_len(&result)?;
        if snapshot_bytes > MAX_RESULT_BYTES || result_bytes > MAX_RESULT_BYTES {
            self.fail(task_id, "Designer preview worker response exceeded 1 MiB.")?;
            return Ok(false);
        }
        if !result.is_object() {
            self.fail(
                task_id,
                "Designer preview worker result must be a JSON object.",
            )?;
            return Err("Designer preview worker result must be a JSON object.".into());
        }
        let result = match bounded_result(result) {
            Ok(result) => result,
            Err(error) => {
                self.fail(task_id, &error)?;
                return Ok(false);
            }
        };
        let mut inner = self.lock();
        let Some(task) = inner.tasks.get(task_id) else {
            return Ok(false);
        };
        if !task.taken || task.response.is_some() || task.deadline <= Instant::now() {
            return Ok(false);
        }
        let try_id = task.try_id.clone();
        let kind = task.kind;
        let owner = task.owner.clone();
        let advance_ms = task.advance_ms;
        let output = result;
        let Some(session) = inner.sessions.get_mut(&try_id) else {
            return Ok(false);
        };
        if session.owner != owner {
            return Ok(false);
        }
        let completed_sequence = match (&session.phase, kind) {
            (SessionPhase::Beginning(id), TaskKind::Begin) if id == task_id => {
                session.snapshot = Some(snapshot);
                session.phase = SessionPhase::Ready;
                session.touched = Instant::now();
                0
            }
            (SessionPhase::Stepping(id), TaskKind::Step) if id == task_id => {
                let Some(sequence) = session.sequence.checked_add(1) else {
                    return Ok(false);
                };
                session.snapshot = Some(snapshot);
                session.sequence = sequence;
                session.elapsed_ms = session.elapsed_ms.saturating_add(advance_ms);
                session.phase = SessionPhase::Ready;
                session.touched = Instant::now();
                sequence
            }
            _ => return Ok(false),
        };
        let mut response = output;
        let object = response
            .as_object_mut()
            .expect("result shape checked above");
        object.remove("snapshot");
        object.remove("tryId");
        object.remove("sequence");
        object.remove("state");
        if kind == TaskKind::Step {
            object.insert("sequence".into(), Value::from(completed_sequence));
        }
        inner
            .tasks
            .get_mut(task_id)
            .expect("task retained")
            .response = Some(Ok(response));
        self.ready.notify_all();
        Ok(true)
    }

    pub(crate) fn fail(&self, task_id: &str, message: &str) -> Result<bool, String> {
        let message = bounded_message(message);
        let mut inner = self.lock();
        let Some(task) = inner.tasks.get(task_id) else {
            return Ok(false);
        };
        if task.response.is_some() || task.deadline <= Instant::now() {
            return Ok(false);
        }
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
            Some(0) => Self::remove_session(&mut inner, &try_id),
            Some(1) => {
                if let Some(session) = inner.sessions.get_mut(&try_id) {
                    session.phase = SessionPhase::Ready;
                    session.touched = Instant::now();
                }
            }
            _ => return Ok(false),
        }
        let task = inner.tasks.get_mut(task_id).expect("task retained");
        task.response = Some(Err(message));
        task.artifact = Arc::new(Value::Null);
        self.ready.notify_all();
        Ok(true)
    }

    pub(crate) fn retire_owner(&self, owner: &str) {
        let mut inner = self.lock();
        let ids = inner
            .sessions
            .iter()
            .filter(|(_, session)| session.owner == owner)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in ids {
            Self::remove_session(&mut inner, &id);
        }
        let task_ids = inner
            .tasks
            .iter()
            .filter(|(_, task)| task.owner == owner)
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in task_ids {
            inner.tasks.remove(&id);
        }
        inner.tombstones.retain(|entry| entry.owner != owner);
        let Inner { tasks, queue, .. } = &mut *inner;
        queue.retain(|id| tasks.contains_key(id));
        self.ready.notify_all();
    }

    pub(crate) fn fail_pending(&self, reason: &str) {
        let message = bounded_message(reason);
        let mut inner = self.lock();
        let task_ids = inner
            .tasks
            .iter()
            .filter(|(_, task)| task.response.is_none())
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for task_id in task_ids {
            Self::fail_locked(&mut inner, &task_id, message.clone());
        }
        inner.queue.clear();
        self.ready.notify_all();
    }

    pub(crate) fn shutdown(&self) {
        let mut inner = self.lock();
        if inner.shutdown {
            return;
        }
        inner.shutdown = true;
        let task_ids = inner
            .tasks
            .iter()
            .filter(|(_, task)| task.response.is_none())
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for task_id in task_ids {
            Self::fail_locked(
                &mut inner,
                &task_id,
                "Designer preview sessions shut down.".into(),
            );
        }
        inner.sessions.clear();
        inner.tombstones.clear();
        inner.retained_artifact_bytes = 0;
        self.ready.notify_all();
    }

    pub(super) fn await_task(&self, task_id: &str) -> Result<Value, String> {
        let deadline = Instant::now() + RPC_TIMEOUT;
        let mut inner = self.lock();
        loop {
            let Some(task) = inner.tasks.get(task_id) else {
                return Err("Designer preview request was cancelled.".into());
            };
            if let Some(result) = &task.response {
                let result = result.clone();
                inner.tasks.remove(task_id);
                inner.queue.retain(|id| id != task_id);
                return result;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                Self::timeout_task(&mut inner, task_id);
                return Err("Designer preview worker timed out after 12 seconds.".into());
            }
            let (next, timeout) = self
                .ready
                .wait_timeout(inner, remaining)
                .unwrap_or_else(|error| error.into_inner());
            inner = next;
            if timeout.timed_out() {
                Self::timeout_task(&mut inner, task_id);
                return Err("Designer preview worker timed out after 12 seconds.".into());
            }
        }
    }
}
