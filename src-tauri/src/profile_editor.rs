use crate::mounted_editor::{self, canonical_id, require_main, Lease, PendingSnapshots};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Instant;
use tauri::{Manager, WebviewWindow};
use uuid::Uuid;

mod discard;
pub(crate) mod mutation;
pub(crate) mod open;

const EVENT: &str = "profile-editor-snapshot";
const CHUNK_BYTES: usize = 32 * 1024;
const MAX_DRAFT_BYTES: usize = osg_profiles::MAX_EDITOR_REQUEST_BYTES;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Snapshot {
    editor_id: Uuid,
    editor_revision: u64,
    profile_id: Uuid,
    base_revision: Option<u64>,
    dirty: bool,
    busy: bool,
    read_only: bool,
    conflict: bool,
    can_undo: bool,
    can_redo: bool,
    draft: Option<Draft>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Draft {
    document: Value,
    assignments: Vec<Value>,
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

impl Snapshot {
    fn metadata(&self) -> Value {
        json!({"binding":"visible-editor","editorId":self.editor_id,"editorRevision":self.editor_revision,
            "profileId":self.profile_id,"baseRevision":self.base_revision,"dirty":self.dirty,
            "busy":self.busy,"readOnly":self.read_only,"conflict":self.conflict,
            "canUndo":self.can_undo,"canRedo":self.can_redo})
    }

    fn read(&self, request: &Value) -> Result<Value, String> {
        let draft = self
            .draft
            .as_ref()
            .filter(|draft| draft.document["id"] == json!(self.profile_id))
            .ok_or("The mounted profile editor did not provide its exact draft.")?;
        let bytes = serde_json::to_vec(draft).map_err(|error| error.to_string())?;
        let offset = usize::try_from(request["offset"].as_u64().unwrap_or_default())
            .map_err(|_| "The profile draft offset is out of bounds.")?;
        if bytes.len() > MAX_DRAFT_BYTES || offset >= bytes.len() {
            return Err("The profile draft size or read offset is out of bounds.".into());
        }
        let expected_revision = request["expectedEditorRevision"].as_u64();
        if (offset > 0 || expected_revision.is_some())
            && expected_revision != Some(self.editor_revision)
        {
            return Err("The profile editor revision changed. Restart the draft read.".into());
        }
        let draft_hash = digest(&bytes);
        let expected_hash = request["expectedDraftHash"].as_str();
        if (offset > 0 || expected_hash.is_some()) && expected_hash != Some(draft_hash.as_str()) {
            return Err("The profile draft content changed. Restart the draft read.".into());
        }
        let end = (offset + CHUNK_BYTES).min(bytes.len());
        let mut data = self.metadata();
        data["draftHash"] = json!(draft_hash);
        data["documentHash"] = json!(digest(
            &serde_json::to_vec(&draft.document).map_err(|error| error.to_string())?
        ));
        data["assignmentsHash"] = json!(digest(
            &serde_json::to_vec(&draft.assignments).map_err(|error| error.to_string())?
        ));
        data["byteLength"] = json!(bytes.len());
        data["base64"] = json!(STANDARD.encode(&bytes[offset..end]));
        data["nextOffset"] = json!((end < bytes.len()).then_some(end));
        Ok(data)
    }
}

#[derive(Default)]
struct State {
    pending: PendingSnapshots<Snapshot>,
    lease: Option<Lease>,
    mutation: Option<mutation::PendingMutation>,
    opening: Option<open::PendingOpen>,
    page: u64,
    stopped: bool,
}

#[derive(Default)]
pub(crate) struct EditorBridge {
    desktop: OnceLock<tauri::AppHandle>,
    state: Mutex<State>,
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
            state.lease = None;
            state.mutation = None;
            state.opening = None;
            state.page = state.page.wrapping_add(1);
        }
    }

    pub(crate) fn shutdown(&self) {
        let mut state = self.lock();
        state.stopped = true;
        state.pending.clear();
        state.lease = None;
        state.mutation = None;
        state.opening = None;
    }

    pub(crate) fn retire_owner(&self, owner: &str) {
        let mut state = self.lock();
        if state
            .opening
            .as_ref()
            .is_some_and(|pending| pending.owned_by(owner))
        {
            state.opening = None;
        }
        if state
            .mutation
            .as_ref()
            .is_some_and(|pending| pending.unclaimed_by(owner))
        {
            state.mutation = None;
        }
        if state
            .lease
            .as_ref()
            .is_some_and(|lease| lease.owner == owner)
        {
            state.lease = None;
        }
    }

    pub(crate) fn handles(command: &str) -> bool {
        matches!(
            command,
            "profile_editor_status"
                | "profile_editor_attach"
                | "profile_editor_read"
                | "profile_editor_release"
                | "profile_editor_change"
                | "profile_editor_history"
                | "profile_editor_discard"
                | "profile_editor_begin"
                | "profile_mounted_save"
        )
    }

    pub(crate) fn request<G>(
        &self,
        command: &str,
        owner: &str,
        request: &Value,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        self.request_with(command, owner, request, authorize, |editor, include| {
            self.sample(editor, include)
        })
    }

    fn sample(&self, editor: Option<Uuid>, include: bool) -> Result<(u64, Snapshot), String> {
        let app = self
            .desktop
            .get()
            .ok_or("The local Profiles window is unavailable.")?;
        mounted_editor::sample(
            app,
            EVENT,
            editor,
            include,
            |id, sender| {
                let mut state = self.lock();
                let stopped = state.stopped;
                mounted_editor::queue_snapshot(&mut state.pending, id, sender, stopped)?;
                Ok(state.page)
            },
            |id| {
                self.lock().pending.remove(&id);
            },
        )
    }

    fn request_with<G>(
        &self,
        command: &str,
        owner: &str,
        request: &Value,
        authorize: impl FnOnce() -> Result<G, String>,
        sample: impl FnOnce(Option<Uuid>, bool) -> Result<(u64, Snapshot), String>,
    ) -> Result<Value, String> {
        let session = matches!(command, "profile_editor_read" | "profile_editor_release")
            .then(|| canonical_id(request, "sessionId"))
            .transpose()?;
        if command == "profile_editor_release" {
            let _authorized = authorize()?;
            let mut state = self.lock();
            let session = session.expect("release requires a session");
            if state.opening.is_some() {
                return Err("The Profiles editor is opening a draft.".into());
            }
            Lease::owned(&mut state.lease, owner, session, Instant::now())?;
            if let Some(pending) = state.mutation.as_ref() {
                if pending.claimed_for(session) {
                    return Err("The Profiles editor is finishing an admitted edit. Inspect it before releasing.".into());
                }
                if pending.unclaimed_by(owner) {
                    state.mutation = None;
                }
            }
            state.lease = None;
            return Ok(json!({"released":true}));
        }
        let (editor, previous) = if command == "profile_editor_attach" {
            let previous = Lease::current(&mut self.lock().lease, Instant::now())
                .map(|lease| lease.session_id);
            (Some(canonical_id(request, "editorId")?), previous)
        } else if let Some(session) = session {
            let owned =
                Lease::owned(&mut self.lock().lease, owner, session, Instant::now())?.editor_id;
            (Some(owned), None)
        } else {
            (None, None)
        };
        let (page, snapshot) = sample(editor, session.is_some())?;
        let _authorized = authorize()?;
        let mut state = self.lock();
        if state.stopped || state.page != page || editor.is_some_and(|id| id != snapshot.editor_id)
        {
            return Err("The mounted Profiles editor changed. Read its status again.".into());
        }
        let now = Instant::now();
        let mut data = snapshot.metadata();
        match command {
            "profile_editor_status" => {
                data["attached"] = json!(Lease::current(&mut state.lease, now)
                    .is_some_and(|lease| lease.editor_id == snapshot.editor_id));
            }
            "profile_editor_attach" => {
                if state.mutation.is_some() || state.opening.is_some() {
                    return Err("The Profiles editor is handling another operation.".into());
                }
                if request["expectedEditorRevision"].as_u64() != Some(snapshot.editor_revision) {
                    return Err(
                        "The mounted Profiles editor revision changed. Read its status again."
                            .into(),
                    );
                }
                data["sessionId"] = json!(Lease::attach(
                    &mut state.lease,
                    owner,
                    snapshot.editor_id,
                    previous,
                    now
                )?);
            }
            "profile_editor_read" => {
                let session = session.expect("read requires a session");
                let lease = Lease::owned(&mut state.lease, owner, session, now)?;
                lease.touched = now;
                drop(state);
                drop(_authorized);
                data = snapshot.read(request)?;
                data["sessionId"] = json!(session);
            }
            _ => return Err("Unknown Profiles editor command.".into()),
        }
        Ok(data)
    }
}

#[tauri::command]
pub(crate) async fn profile_editor_snapshot(
    window: WebviewWindow,
    request_id: Uuid,
    snapshot: Option<Snapshot>,
) -> Result<bool, String> {
    require_main(&window)?;
    let gateway = window.state::<crate::NativeGateway>();
    let mut state = gateway.0.profile_editor.lock();
    Ok(mounted_editor::answer_snapshot(
        &mut state.pending,
        request_id,
        snapshot,
    ))
}

#[cfg(test)]
mod tests;
