use super::*;
use crate::gateways::McpAuthorization;
use std::sync::mpsc;
use std::time::Duration;
use tauri::Emitter;

const EVENT: &str = "profile-editor-open";
const OPEN_TIMEOUT: Duration = Duration::from_secs(12);

#[derive(Clone, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "lowercase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
enum Source {
    Blank {
        name: String,
    },
    Copy {
        profile_id: Uuid,
        expected_revision: u64,
    },
    Saved {
        profile_id: Uuid,
        expected_revision: u64,
    },
}

impl Source {
    fn saved_base(&self) -> Option<(Uuid, u64)> {
        match *self {
            Self::Copy {
                profile_id,
                expected_revision,
            }
            | Self::Saved {
                profile_id,
                expected_revision,
            } => Some((profile_id, expected_revision)),
            Self::Blank { .. } => None,
        }
    }

    fn matches(&self, snapshot: &Snapshot) -> bool {
        match *self {
            Self::Saved {
                profile_id,
                expected_revision,
            } => {
                snapshot.profile_id == profile_id
                    && snapshot.base_revision == Some(expected_revision)
            }
            Self::Copy { profile_id, .. } => {
                snapshot.profile_id != profile_id && snapshot.base_revision.is_none()
            }
            Self::Blank { .. } => snapshot.base_revision.is_none(),
        }
    }
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ExpectedEditor {
    editor_id: Uuid,
    editor_revision: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenTask {
    source: Source,
    expected_editor: Option<ExpectedEditor>,
}

impl OpenTask {
    fn decode(request: &Value) -> Result<Self, String> {
        if request["binding"] != "visible-editor" || request.get("expectedEditor").is_none() {
            return Err(
                "Provide the visible-editor binding and the observed editor or explicit null."
                    .into(),
            );
        }
        let mut source: Source =
            serde_json::from_value(request["source"].clone()).map_err(|error| error.to_string())?;
        if let Source::Blank { name } = &mut source {
            let trimmed = name.trim();
            if !osg_profiles::validation::valid_name(trimmed) {
                return Err("Provide a profile name of 1–80 characters.".into());
            }
            *name = trimmed.to_owned();
        } else if let Some((_, revision)) = source.saved_base() {
            canonical_id(&request["source"], "profileId")?;
            if !(1..=osg_profiles::MAX_REVISION).contains(&revision) {
                return Err("Provide the exact saved profile revision.".into());
            }
        }
        let expected_editor: Option<ExpectedEditor> =
            serde_json::from_value(request["expectedEditor"].clone())
                .map_err(|error| error.to_string())?;
        if expected_editor.is_some() {
            canonical_id(&request["expectedEditor"], "editorId")?;
        }
        Ok(Self {
            source,
            expected_editor,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Queued,
    Preparing,
    Confirmed { previous: Option<Uuid> },
}

pub(super) struct PendingOpen {
    id: Uuid,
    authorization: McpAuthorization,
    task: OpenTask,
    deadline: Instant,
    phase: Phase,
    reply: mpsc::SyncSender<Result<Value, String>>,
}

impl PendingOpen {
    pub(super) fn owned_by(&self, owner: &str) -> bool {
        self.authorization.client() == owner
    }

    fn live(&self, id: Uuid) -> bool {
        self.id == id && Instant::now() < self.deadline
    }
}

impl EditorBridge {
    pub(crate) fn open<G>(
        &self,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let app = self
            .desktop
            .get()
            .ok_or("The local Profiles window is unavailable.")?;
        self.open_with(request, authorization, authorize, |id| {
            app.emit_to(
                tauri::EventTarget::webview_window("main"),
                EVENT,
                json!({"requestId":id}),
            )
            .is_ok()
        })
    }

    fn open_with<G>(
        &self,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
        emit: impl FnOnce(Uuid) -> bool,
    ) -> Result<Value, String> {
        let task = OpenTask::decode(request)?;
        let id = Uuid::new_v4();
        let (reply, response) = mpsc::sync_channel(1);
        {
            let _authorized = authorize()?;
            let mut state = self.lock();
            if state.stopped || state.opening.is_some() || state.mutation.is_some() {
                return Err(
                    "The Profiles editor is unavailable or handling another operation.".into(),
                );
            }
            state.opening = Some(PendingOpen {
                id,
                authorization,
                task,
                deadline: Instant::now() + OPEN_TIMEOUT,
                phase: Phase::Queued,
                reply,
            });
        }
        let result = emit(id)
            .then(|| response.recv_timeout(OPEN_TIMEOUT).ok())
            .flatten();
        let mut state = self.lock();
        if state
            .opening
            .as_ref()
            .is_some_and(|pending| pending.id == id)
        {
            state.opening = None;
        }
        result.ok_or("Opening the profile was not confirmed. Inspect the visible editor before trying again.")?
    }

    pub(crate) fn open_authorization(&self, id: Uuid) -> Option<McpAuthorization> {
        self.lock()
            .opening
            .as_ref()
            .filter(|pending| pending.live(id))
            .map(|pending| pending.authorization.clone())
    }

    pub(crate) fn take_open(&self, id: Uuid) -> Option<OpenTask> {
        let mut state = self.lock();
        let pending = state
            .opening
            .as_mut()
            .filter(|pending| pending.live(id) && pending.phase == Phase::Queued)?;
        pending.phase = Phase::Preparing;
        Some(pending.task.clone())
    }

    pub(crate) fn confirm_open(
        &self,
        id: Uuid,
        visible: Option<ExpectedEditor>,
        protected: &[Uuid],
        prepare: impl FnOnce(Option<(Uuid, u64)>, bool) -> Result<Value, String>,
    ) -> Result<Value, String> {
        let mut state = self.lock();
        let pending = state
            .opening
            .as_ref()
            .filter(|pending| pending.live(id) && pending.phase == Phase::Preparing)
            .ok_or("The Profiles open request is unavailable.")?;
        if protected.len() > 1
            || visible
                .as_ref()
                .is_some_and(|visible| !protected.contains(&visible.editor_id))
            || visible != pending.task.expected_editor
        {
            return Err("The visible Profiles editor changed. Read its status again.".into());
        }
        let owner = pending.authorization.client().to_owned();
        let source = pending.task.source.saved_base();
        let new_draft = !matches!(pending.task.source, Source::Saved { .. });
        if Lease::current(&mut state.lease, Instant::now())
            .is_some_and(|lease| lease.owner != owner && protected.contains(&lease.editor_id))
        {
            return Err("The mounted Profiles editor belongs to a different MCP client.".into());
        }
        // The native caller holds the originating authorization while loading the
        // exact source and its local assignments. No renderer-provided data is saved.
        let prepared = prepare(source, new_draft)?;
        state
            .opening
            .as_mut()
            .expect("confirmed request is retained")
            .phase = Phase::Confirmed {
            previous: protected.first().copied(),
        };
        Ok(prepared)
    }

    pub(crate) fn finish_open(
        &self,
        id: Uuid,
        snapshot: Option<Snapshot>,
        error: Option<String>,
    ) -> bool {
        let mut state = self.lock();
        let Some(pending) = state.opening.as_ref().filter(|pending| pending.live(id)) else {
            return false;
        };
        let outcome = match (pending.phase, snapshot, error) {
            (Phase::Preparing | Phase::Confirmed { .. }, None, Some(error)) => {
                Err(error.chars().take(320).collect())
            }
            (Phase::Confirmed { previous }, Some(snapshot), None)
                if previous != Some(snapshot.editor_id)
                    && pending.task.source.matches(&snapshot)
                    && snapshot.draft.is_none() =>
            {
                let owner = pending.authorization.client().to_owned();
                let now = Instant::now();
                let previous_session =
                    Lease::current(&mut state.lease, now).map(|lease| lease.session_id);
                Lease::attach(
                    &mut state.lease,
                    &owner,
                    snapshot.editor_id,
                    previous_session,
                    now,
                )
                .map(|session| {
                    let mut data = snapshot.metadata();
                    data["sessionId"] = json!(session);
                    data["effects"] = json!({"saved":false,"applied":false});
                    data
                })
            }
            _ => return false,
        };
        state
            .opening
            .take()
            .is_some_and(|pending| pending.reply.try_send(outcome).is_ok())
    }
}

#[tauri::command]
pub(crate) async fn profile_editor_take_open(
    window: WebviewWindow,
    request_id: Uuid,
) -> Result<Option<OpenTask>, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .take_profile_editor_open(request_id)
}

#[tauri::command]
pub(crate) async fn profile_editor_confirm_open(
    window: WebviewWindow,
    request_id: Uuid,
    visible_editor: Option<ExpectedEditor>,
    protected_editors: Vec<Uuid>,
) -> Result<Value, String> {
    require_main(&window)?;
    let gateway = window.state::<crate::NativeGateway>().0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        gateway.confirm_profile_editor_open(request_id, visible_editor, &protected_editors)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn profile_editor_open_result(
    window: WebviewWindow,
    request_id: Uuid,
    snapshot: Option<Snapshot>,
    error: Option<String>,
) -> Result<bool, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .finish_profile_editor_open(request_id, snapshot, error)
}

#[cfg(test)]
mod tests;
