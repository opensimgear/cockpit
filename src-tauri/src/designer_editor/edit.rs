use super::*;
use crate::gateways::McpAuthorization;

const EDIT_EVENT: &str = "designer-editor-edit";
const EDIT_TIMEOUT: Duration = Duration::from_secs(8);

#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum Edit {
    Replace { draft: Value },
    Undo,
    Redo,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct EditTask {
    editor_id: Uuid,
    expected_editor_revision: u64,
    edit: Edit,
}

pub(super) struct PendingEdit {
    id: Uuid,
    owner: String,
    session: Uuid,
    editor_id: Uuid,
    expected_revision: u64,
    authorization: McpAuthorization,
    deadline: Instant,
    task: Option<EditTask>,
    reply: mpsc::SyncSender<Result<Snapshot, String>>,
}

impl PendingEdit {
    pub(super) fn unclaimed_by(&self, owner: &str) -> bool {
        self.owner == owner && self.task.is_some()
    }

    pub(super) fn claimed_for(&self, session: Uuid) -> bool {
        self.session == session && self.task.is_none()
    }

    fn ready(&self, id: Uuid) -> bool {
        self.id == id && Instant::now() < self.deadline && self.task.is_some()
    }
}

impl EditorBridge {
    pub(crate) fn edit_upload<G>(
        &self,
        command: &str,
        owner: &str,
        request: &Value,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let _authorized = authorize()?;
        let number = |name| {
            request[name]
                .as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .ok_or("Provide a bounded designer upload length or offset.")
        };
        let text = |name| {
            request[name]
                .as_str()
                .ok_or("Provide the designer upload hash or chunk.")
        };
        match command {
            "designer_editor_upload_begin" => {
                self.uploads
                    .begin(owner, number("byteLength")?, text("expectedHash")?)
            }
            "designer_editor_upload_chunk" => self.uploads.append(
                owner,
                &canonical_id(request, "uploadId")?.to_string(),
                number("offset")?,
                text("base64")?,
            ),
            _ => Err("Unknown designer upload command.".into()),
        }
    }

    fn decode_edit(&self, owner: &str, input: &Value) -> Result<Edit, String> {
        if input["kind"] == "replace" && input.get("uploadId").is_some() {
            if input.as_object().is_none_or(|object| object.len() != 2) {
                return Err("Supply exactly one replacement draft or upload.".into());
            }
            let draft = self
                .uploads
                .read(owner, &canonical_id(input, "uploadId")?.to_string())?;
            if !draft.is_object() {
                return Err("Designer replacement requires a draft object.".into());
            }
            return Ok(Edit::Replace { draft });
        }
        let edit: Edit =
            serde_json::from_value(input.clone()).map_err(|_| "Invalid designer edit.")?;
        if let Edit::Replace { draft } = &edit {
            if !draft.is_object()
                || serde_json::to_vec(draft).map_err(|e| e.to_string())?.len() > MAX_DRAFT_BYTES
            {
                return Err(
                    "Designer replacement requires a draft object of at most 8 MiB.".into(),
                );
            }
        }
        Ok(edit)
    }

    pub(crate) fn edit_request<G>(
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
        self.exchange_edit(owner, request, authorization, authorize, |id| {
            app.emit_to(
                tauri::EventTarget::webview_window("main"),
                EDIT_EVENT,
                json!({"requestId":id}),
            )
            .is_ok()
        })
    }

    fn exchange_edit<G>(
        &self,
        owner: &str,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
        emit: impl FnOnce(Uuid) -> bool,
    ) -> Result<Value, String> {
        let (id, session, response) =
            self.enqueue_edit(owner, request, authorization, authorize)?;
        let result = emit(id)
            .then(|| response.recv_timeout(EDIT_TIMEOUT).ok())
            .flatten();
        let mut state = self.lock();
        if state.edit.as_ref().is_some_and(|pending| pending.id == id) {
            state.edit = None;
        }
        let snapshot = result.ok_or(
            "The designer edit was not confirmed. Inspect the active draft before another edit.",
        )??;
        let mut result = snapshot.metadata();
        result["sessionId"] = json!(session);
        Ok(result)
    }

    fn enqueue_edit<G>(
        &self,
        owner: &str,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<(Uuid, Uuid, mpsc::Receiver<Result<Snapshot, String>>), String> {
        let session = canonical_id(request, "sessionId")?;
        let expected_revision = request["expectedEditorRevision"]
            .as_u64()
            .ok_or("Provide the exact designer editor revision.")?;
        let edit = self.decode_edit(owner, &request["edit"])?;
        let _authorized = authorize()?;
        let now = Instant::now();
        let mut state = self.lock();
        if state.stopped || state.edit.is_some() || state.open.is_some() {
            return Err("The mounted designer is unavailable or editing another draft.".into());
        }
        let editor_id = state.owned(owner, session, now)?.editor_id;
        let (reply, response) = mpsc::sync_channel(1);
        let id = Uuid::new_v4();
        state.edit = Some(PendingEdit {
            id,
            owner: owner.to_owned(),
            session,
            editor_id,
            expected_revision,
            authorization,
            deadline: now + EDIT_TIMEOUT,
            task: Some(EditTask {
                editor_id,
                expected_editor_revision: expected_revision,
                edit,
            }),
            reply,
        });
        Ok((id, session, response))
    }

    pub(crate) fn edit_authorization(&self, id: Uuid) -> Option<McpAuthorization> {
        let state = self.lock();
        state
            .edit
            .as_ref()
            .filter(|pending| pending.ready(id))
            .map(|pending| pending.authorization.clone())
    }

    pub(crate) fn take_edit(&self, id: Uuid) -> Option<EditTask> {
        let mut state = self.lock();
        let pending = state.edit.as_ref().filter(|pending| pending.ready(id))?;
        let editor = pending.editor_id;
        let session = pending.session;
        let owner = pending.owner.clone();
        let lease = state.owned(&owner, session, Instant::now()).ok()?;
        if lease.editor_id != editor {
            return None;
        }
        lease.touched = Instant::now();
        state.edit.as_mut()?.task.take()
    }

    fn finish_edit(&self, id: Uuid, snapshot: Option<Snapshot>, error: Option<String>) -> bool {
        let mut state = self.lock();
        let Some(pending) = state
            .edit
            .as_ref()
            .filter(|pending| pending.id == id && pending.task.is_none())
        else {
            return false;
        };
        let response = match (snapshot, error) {
            (Some(snapshot), None)
                if snapshot.editor_id == pending.editor_id
                    && snapshot.editor_revision >= pending.expected_revision
                    && snapshot.draft.is_none() =>
            {
                Ok(snapshot)
            }
            (None, Some(error)) => Err(error.chars().take(320).collect()),
            _ => return false,
        };
        state
            .edit
            .take()
            .is_some_and(|pending| pending.reply.try_send(response).is_ok())
    }
}

#[tauri::command]
pub(crate) async fn designer_editor_take_edit(
    window: WebviewWindow,
    request_id: Uuid,
) -> Result<Option<EditTask>, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .take_designer_edit(request_id)
}

#[tauri::command]
pub(crate) async fn designer_editor_edit_result(
    window: WebviewWindow,
    request_id: Uuid,
    snapshot: Option<Snapshot>,
    error: Option<String>,
) -> Result<bool, String> {
    require_main(&window)?;
    Ok(window
        .state::<crate::NativeGateway>()
        .0
        .designer_editor
        .finish_edit(request_id, snapshot, error))
}

#[cfg(test)]
mod tests;
