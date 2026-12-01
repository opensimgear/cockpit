use crate::designer_compiler::uploads::Uploads;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{mpsc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};
use tauri::{Emitter, Manager, WebviewWindow};
use uuid::Uuid;

mod discard;
pub(crate) mod edit;
pub(crate) mod open;
pub(crate) mod save;
mod save_publish;

const EVENT: &str = "designer-editor-snapshot";
const LEASE_IDLE: Duration = Duration::from_secs(120);
const MAX_DRAFT_BYTES: usize = 8 * 1024 * 1024;
const CHUNK_BYTES: usize = 32 * 1024;
const MAX_PENDING: usize = 8;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Snapshot {
    editor_id: Uuid,
    editor_revision: u64,
    kind: Kind,
    dirty: bool,
    can_undo: bool,
    can_redo: bool,
    busy: bool,
    draft: Option<Value>,
}

#[derive(Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Widget,
    Panel,
}

impl Snapshot {
    fn metadata(&self) -> Value {
        json!({"editorId":self.editor_id,"editorRevision":self.editor_revision,
            "kind":self.kind,"dirty":self.dirty,"canUndo":self.can_undo,
            "canRedo":self.can_redo,"busy":self.busy})
    }

    fn read(self, offset: usize) -> Result<Value, String> {
        let draft = self
            .draft
            .as_ref()
            .and_then(Value::as_object)
            .ok_or("The mounted designer did not provide its draft.")?;
        let bytes = serde_json::to_vec(draft).map_err(|error| error.to_string())?;
        if bytes.len() > MAX_DRAFT_BYTES || offset >= bytes.len() {
            return Err("The draft size or read offset is out of bounds.".into());
        }
        let end = (offset + CHUNK_BYTES).min(bytes.len());
        let mut result = self.metadata();
        result["byteLength"] = json!(bytes.len());
        result["base64"] = json!(STANDARD.encode(&bytes[offset..end]));
        result["nextOffset"] = json!((end < bytes.len()).then_some(end));
        Ok(result)
    }
}

struct Lease {
    owner: String,
    session_id: Uuid,
    editor_id: Uuid,
    touched: Instant,
}

#[derive(Default)]
struct State {
    pending: HashMap<Uuid, mpsc::SyncSender<Option<Snapshot>>>,
    lease: Option<Lease>,
    edit: Option<edit::PendingEdit>,
    open: Option<open::PendingOpen>,
    save: Option<save::PendingSave>,
    page: u64,
    stopped: bool,
}

impl State {
    fn lease(&mut self, now: Instant) -> Option<&mut Lease> {
        if self
            .lease
            .as_ref()
            .is_some_and(|lease| now.duration_since(lease.touched) >= LEASE_IDLE)
        {
            self.lease = None;
        }
        self.lease.as_mut()
    }

    fn attach(
        &mut self,
        owner: &str,
        editor: Uuid,
        previous: Option<Uuid>,
        now: Instant,
    ) -> Result<Uuid, String> {
        if let Some(lease) = self.lease(now) {
            if lease.editor_id == editor {
                if lease.owner != owner {
                    return Err("The mounted designer belongs to a different MCP client.".into());
                }
                lease.touched = now;
                return Ok(lease.session_id);
            }
            if Some(lease.session_id) != previous {
                return Err(
                    "The designer attachment changed while the editor was being inspected.".into(),
                );
            }
        }
        let session_id = Uuid::new_v4();
        self.lease = Some(Lease {
            owner: owner.to_owned(),
            session_id,
            editor_id: editor,
            touched: now,
        });
        Ok(session_id)
    }

    fn owned(&mut self, owner: &str, session: Uuid, now: Instant) -> Result<&mut Lease, String> {
        self.lease(now)
            .filter(|lease| lease.owner == owner && lease.session_id == session)
            .ok_or_else(|| "Unknown, expired, or unowned designer editor session.".into())
    }
}

#[derive(Default)]
pub(crate) struct EditorBridge {
    desktop: OnceLock<tauri::AppHandle>,
    state: Mutex<State>,
    uploads: Uploads,
}

impl EditorBridge {
    pub(crate) fn bind(&self, app: tauri::AppHandle) {
        let _ = self.desktop.set(app);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub(crate) fn page_started(&self, label: &str) {
        if label == "main" {
            let mut state = self.lock();
            state.pending.clear();
            state.edit = None;
            state.open = None;
            if let Some(pending) = state.save.take() {
                pending.window_closed();
            }
            state.lease = None;
            state.page = state.page.wrapping_add(1);
        }
    }

    pub(crate) fn shutdown(&self) {
        let mut state = self.lock();
        state.stopped = true;
        state.pending.clear();
        state.edit = None;
        state.open = None;
        if let Some(pending) = state.save.take() {
            pending.window_closed();
        }
        state.lease = None;
        drop(state);
        self.uploads.clear();
    }

    pub(crate) fn retire_owner(&self, owner: &str) {
        self.uploads.retire_owner(owner);
        let mut state = self.lock();
        if state.save.as_ref().is_some_and(|pending| pending.uncommitted_for(owner)) {
            state.save = None;
        }
        if state
            .open
            .as_ref()
            .is_some_and(|pending| pending.owned_by(owner))
        {
            state.open = None;
        }
        if state
            .edit
            .as_ref()
            .is_some_and(|pending| pending.unclaimed_by(owner))
        {
            state.edit = None;
        }
        if state
            .lease
            .as_ref()
            .is_some_and(|lease| lease.owner == owner)
        {
            state.lease = None;
        }
    }

    fn answer(&self, id: Uuid, snapshot: Option<Snapshot>) -> bool {
        self.lock()
            .pending
            .remove(&id)
            .is_some_and(|sender| sender.try_send(snapshot).is_ok())
    }

    fn sample(&self, editor: Option<Uuid>, include_draft: bool) -> Result<(u64, Snapshot), String> {
        let app = self
            .desktop
            .get()
            .ok_or("The local designer window is unavailable.")?;
        let id = Uuid::new_v4();
        let (sender, receiver) = mpsc::sync_channel(1);
        let page = {
            let mut state = self.lock();
            if state.stopped || state.pending.len() >= MAX_PENDING {
                return Err("The mounted designer is unavailable or busy.".into());
            }
            state.pending.insert(id, sender);
            state.page
        };
        let payload = json!({"requestId":id,"editorId":editor,"includeDraft":include_draft});
        let received = app
            .emit_to(tauri::EventTarget::webview_window("main"), EVENT, payload)
            .map(|()| receiver.recv_timeout(Duration::from_secs(2)));
        self.lock().pending.remove(&id);
        let snapshot = received
            .ok()
            .and_then(Result::ok)
            .flatten()
            .ok_or("The requested designer is no longer visible in Cockpit.")?;
        if editor.is_some_and(|id| id != snapshot.editor_id) {
            return Err("The visible designer changed.".into());
        }
        Ok((page, snapshot))
    }

    pub(crate) fn handles(command: &str) -> bool {
        matches!(
            command,
            "designer_editor_status"
                | "designer_editor_attach"
                | "designer_editor_inspect"
                | "designer_editor_release"
                | "designer_editor_edit"
                | "designer_editor_prepare_save"
                | "designer_editor_save"
                | "designer_editor_discard"
                | "designer_editor_open"
                | "designer_editor_upload_begin"
                | "designer_editor_upload_chunk"
        )
    }

    pub(crate) fn request<G>(
        &self,
        command: &str,
        owner: &str,
        request: &Value,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        self.request_with(command, owner, request, authorize, |editor, draft| {
            self.sample(editor, draft)
        })
    }

    fn request_with<G>(
        &self,
        command: &str,
        owner: &str,
        request: &Value,
        authorize: impl FnOnce() -> Result<G, String>,
        sample: impl FnOnce(Option<Uuid>, bool) -> Result<(u64, Snapshot), String>,
    ) -> Result<Value, String> {
        let id = |field: &str| canonical_id(request, field);
        let session = matches!(
            command,
            "designer_editor_inspect" | "designer_editor_release"
        )
        .then(|| id("sessionId"))
        .transpose()?;
        if command == "designer_editor_release" {
            let _guard = authorize()?;
            let mut state = self.lock();
            let session = session.expect("release requires a session");
            state.owned(owner, session, Instant::now())?;
            if state.save.is_some() {
                return Err("The designer is handling a save request.".into());
            }
            if state.open.is_some() {
                return Err(
                    "The designer is opening an editor. Inspect the result before releasing."
                        .into(),
                );
            }
            if state
                .edit
                .as_ref()
                .is_some_and(|pending| pending.claimed_for(session))
            {
                return Err("The designer is finishing an admitted edit. Inspect the result before releasing.".into());
            }
            state.lease = None;
            if state
                .edit
                .as_ref()
                .is_some_and(|pending| pending.unclaimed_by(owner))
            {
                state.edit = None;
            }
            return Ok(json!({"released":true}));
        }
        let (editor, previous_attachment) = if command == "designer_editor_attach" {
            (
                Some(id("editorId")?),
                self.lock()
                    .lease(Instant::now())
                    .map(|lease| lease.session_id),
            )
        } else if let Some(session) = session {
            (
                Some(self.lock().owned(owner, session, Instant::now())?.editor_id),
                None,
            )
        } else {
            (None, None)
        };
        let (page, snapshot) = sample(editor, session.is_some())?;
        let _guard = authorize()?;
        let mut state = self.lock();
        if state.stopped || page != state.page {
            return Err("The Cockpit designer window changed.".into());
        }
        let now = Instant::now();
        let mut result = snapshot.metadata();
        match command {
            "designer_editor_status" => {
                let lease = state
                    .lease(now)
                    .filter(|lease| lease.editor_id == snapshot.editor_id);
                result["attached"] = json!(lease.is_some());
            }
            "designer_editor_attach" => {
                if state.save.is_some() {
                    return Err("The designer is handling a save request.".into());
                }
                if state.open.is_some() {
                    return Err(
                        "The designer is opening an editor. Inspect the result before attaching."
                            .into(),
                    );
                }
                if request["expectedEditorRevision"].as_u64() != Some(snapshot.editor_revision) {
                    return Err(
                        "The mounted designer changed. Read its status before attaching.".into(),
                    );
                }
                result["sessionId"] =
                    json!(state.attach(owner, snapshot.editor_id, previous_attachment, now)?);
            }
            "designer_editor_inspect" => {
                let session = session.expect("inspect requires a session");
                let lease = state.owned(owner, session, now)?;
                let offset = request["offset"].as_u64().unwrap_or_default() as usize;
                let expected = request["expectedEditorRevision"].as_u64();
                if (offset > 0 || expected.is_some()) && expected != Some(snapshot.editor_revision)
                {
                    return Err("The mounted designer changed between draft reads.".into());
                }
                lease.touched = now;
                drop(state);
                drop(_guard);
                result = snapshot.read(offset)?;
                result["sessionId"] = json!(session);
            }
            _ => return Err("Unknown designer editor command.".into()),
        }
        Ok(result)
    }
}

fn canonical_id(request: &Value, field: &str) -> Result<Uuid, String> {
    request[field]
        .as_str()
        .and_then(|value| {
            Uuid::parse_str(value)
                .ok()
                .filter(|id| id.to_string() == value)
        })
        .ok_or_else(|| format!("Provide an exact canonical {field}."))
}

fn require_main(window: &WebviewWindow) -> Result<(), String> {
    if window.label() != "main"
        || !crate::local_document(
            &window.url().map_err(|error| error.to_string())?,
            window.app_handle().config().build.dev_url.as_ref(),
        )
    {
        return Err("Only the local Cockpit window can answer designer editor requests.".into());
    }
    Ok(())
}

#[tauri::command]
pub(crate) async fn designer_editor_snapshot(
    window: WebviewWindow,
    request_id: Uuid,
    snapshot: Option<Snapshot>,
) -> Result<bool, String> {
    require_main(&window)?;
    Ok(window
        .state::<crate::NativeGateway>()
        .0
        .designer_editor
        .answer(request_id, snapshot))
}

#[cfg(test)]
mod tests;
