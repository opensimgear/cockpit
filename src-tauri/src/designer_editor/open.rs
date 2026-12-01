use super::*;
use crate::gateways::McpAuthorization;

const OPEN_EVENT: &str = "designer-editor-open";
const OPEN_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Source {
    Blank {},
    Saved { id: String },
}

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExpectedEditor {
    editor_id: Uuid,
    editor_revision: u64,
}

#[derive(Clone, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OpenTask {
    kind: Kind,
    source: Source,
    expected_workspace_revision: u64,
    expected_library_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_editor: Option<ExpectedEditor>,
}

impl OpenTask {
    fn decode(request: &Value) -> Result<Self, String> {
        let task: Self = serde_json::from_value(json!({
            "kind":request["kind"], "source":request["source"],
            "expectedWorkspaceRevision":request["expectedWorkspaceRevision"],
            "expectedLibraryRevision":request["expectedLibraryRevision"],
            "expectedEditor":request["expectedEditor"],
        }))
        .map_err(|_| "Provide the designer kind, source, and exact workspace revisions.")?;
        if let Source::Saved { id } = &task.source {
            if id.is_empty()
                || id.len() > 64
                || !id.as_bytes()[0].is_ascii_alphanumeric()
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            {
                return Err("Provide an exact saved designer ID.".into());
            }
        }
        if task.expected_editor.is_some() {
            canonical_id(&request["expectedEditor"], "editorId")?;
        }
        Ok(task)
    }

    fn expects(&self, editor_id: Uuid) -> bool {
        self.expected_editor
            .as_ref()
            .is_some_and(|expected| expected.editor_id == editor_id)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Queued,
    Preparing,
    Confirmed,
}

pub(super) struct PendingOpen {
    id: Uuid,
    owner: String,
    authorization: McpAuthorization,
    task: OpenTask,
    deadline: Instant,
    phase: Phase,
    reply: mpsc::SyncSender<Result<Value, String>>,
}

impl PendingOpen {
    pub(super) fn owned_by(&self, owner: &str) -> bool {
        self.owner == owner
    }

    fn live(&self, id: Uuid) -> bool {
        self.id == id && Instant::now() < self.deadline
    }
}

impl EditorBridge {
    pub(crate) fn open_request<G>(
        &self,
        owner: &str,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let app = self
            .desktop
            .get()
            .ok_or("The local designer window is unavailable.")?;
        self.exchange_open(owner, request, authorization, authorize, |id| {
            app.emit_to(
                tauri::EventTarget::webview_window("main"),
                OPEN_EVENT,
                json!({"requestId":id}),
            )
            .is_ok()
        })
    }

    fn exchange_open<G>(
        &self,
        owner: &str,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
        emit: impl FnOnce(Uuid) -> bool,
    ) -> Result<Value, String> {
        let (id, response) = self.enqueue_open(owner, request, authorization, authorize)?;
        let result = emit(id)
            .then(|| response.recv_timeout(OPEN_TIMEOUT).ok())
            .flatten();
        let mut state = self.lock();
        if state.open.as_ref().is_some_and(|pending| pending.id == id) {
            state.open = None;
        }
        result.ok_or(
            "Designer opening was not confirmed. Inspect the visible editor before trying again.",
        )?
    }

    fn enqueue_open<G>(
        &self,
        owner: &str,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<(Uuid, mpsc::Receiver<Result<Value, String>>), String> {
        let task = OpenTask::decode(request)?;
        let _authorized = authorize()?;
        let now = Instant::now();
        let mut state = self.lock();
        if state.stopped || state.open.is_some() || state.edit.is_some() || state.save.is_some() {
            return Err(
                "The mounted designer is unavailable or handling another editor operation.".into(),
            );
        }
        if state
            .lease(now)
            .is_some_and(|lease| lease.owner != owner && task.expects(lease.editor_id))
        {
            return Err("The mounted designer belongs to a different MCP client.".into());
        }
        let (reply, response) = mpsc::sync_channel(1);
        let id = Uuid::new_v4();
        state.open = Some(PendingOpen {
            id,
            owner: owner.to_owned(),
            authorization,
            task,
            deadline: now + OPEN_TIMEOUT,
            phase: Phase::Queued,
            reply,
        });
        Ok((id, response))
    }

    pub(crate) fn open_authorization(&self, id: Uuid) -> Option<McpAuthorization> {
        self.lock()
            .open
            .as_ref()
            .filter(|pending| pending.live(id))
            .map(|pending| pending.authorization.clone())
    }

    pub(crate) fn take_open(&self, id: Uuid) -> Option<OpenTask> {
        let mut state = self.lock();
        let pending = state
            .open
            .as_mut()
            .filter(|pending| pending.live(id) && pending.phase == Phase::Queued)?;
        pending.phase = Phase::Preparing;
        Some(pending.task.clone())
    }

    pub(crate) fn confirm_open(
        &self,
        id: Uuid,
        protected: &[Uuid],
        workspace_revision: u64,
        library_revision: u64,
    ) -> Result<bool, String> {
        let mut state = self.lock();
        if protected.len() > 2 {
            return Ok(false);
        }
        let Some(pending) = state
            .open
            .as_ref()
            .filter(|pending| pending.live(id) && pending.phase == Phase::Preparing)
        else {
            return Ok(false);
        };
        if pending.task.expected_workspace_revision != workspace_revision
            || pending.task.expected_library_revision != library_revision
        {
            return Err(
                "The saved designer workspace changed during opening. Inspect it again.".into(),
            );
        }
        if pending
            .task
            .expected_editor
            .as_ref()
            .is_some_and(|expected| !protected.contains(&expected.editor_id))
        {
            return Ok(false);
        }
        let owner = pending.owner.clone();
        if state
            .lease(Instant::now())
            .is_some_and(|lease| lease.owner != owner && protected.contains(&lease.editor_id))
        {
            return Err("The mounted designer belongs to a different MCP client.".into());
        }
        state.open.as_mut().expect("pending open retained").phase = Phase::Confirmed;
        Ok(true)
    }

    pub(crate) fn finish_open(
        &self,
        id: Uuid,
        snapshot: Option<Snapshot>,
        error: Option<String>,
    ) -> bool {
        let mut state = self.lock();
        let Some(pending) = state.open.as_ref().filter(|pending| pending.live(id)) else {
            return false;
        };
        let accepted = match (snapshot, error) {
            (None, Some(error)) if pending.phase != Phase::Queued => {
                Err(error.chars().take(320).collect())
            }
            (Some(snapshot), None)
                if pending.phase == Phase::Confirmed
                    && snapshot.kind == pending.task.kind
                    && !pending.task.expects(snapshot.editor_id)
                    && snapshot.draft.is_none() =>
            {
                let mut result = snapshot.metadata();
                result["revision"] = json!(pending.task.expected_workspace_revision);
                result["libraryRevision"] = json!(pending.task.expected_library_revision);
                let owner = pending.owner.clone();
                let now = Instant::now();
                let previous = state.lease(now).map(|lease| lease.session_id);
                state
                    .attach(&owner, snapshot.editor_id, previous, now)
                    .map(|session| {
                        result["sessionId"] = json!(session);
                        result
                    })
            }
            _ => return false,
        };
        state
            .open
            .take()
            .is_some_and(|pending| pending.reply.try_send(accepted).is_ok())
    }
}

#[tauri::command]
pub(crate) async fn designer_editor_take_open(
    window: WebviewWindow,
    request_id: Uuid,
) -> Result<Option<OpenTask>, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .take_designer_open(request_id)
}

#[tauri::command]
pub(crate) async fn designer_editor_confirm_open(
    window: WebviewWindow,
    request_id: Uuid,
    protected_editor_ids: Vec<Uuid>,
) -> Result<bool, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .confirm_designer_open(request_id, &protected_editor_ids)
}

#[tauri::command]
pub(crate) async fn designer_editor_open_result(
    window: WebviewWindow,
    request_id: Uuid,
    snapshot: Option<Snapshot>,
    error: Option<String>,
) -> Result<bool, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .finish_designer_open(request_id, snapshot, error)
}

#[cfg(test)]
mod tests;
