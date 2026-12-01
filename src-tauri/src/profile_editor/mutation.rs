use super::*;
use crate::gateways::McpAuthorization;
use crate::mcp_tools::{apply_profile_editor_change, profile_editor_diff};
use std::sync::mpsc;
use std::time::Duration;
use tauri::Emitter;

const EVENT: &str = "profile-editor-mutate";
const EDIT_TIMEOUT: Duration = Duration::from_secs(8);
const SAVE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone, Copy)]
pub(crate) enum Mutation {
    Change,
    History,
    Save,
    Discard { allow_dirty: bool },
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum Action {
    Replace {
        document: Value,
        assignments: Vec<Value>,
    },
    Undo,
    Redo,
    Save,
    Discard {
        #[serde(rename = "allowDirty")]
        allow_dirty: bool,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MutationTask {
    editor_id: Uuid,
    expected_editor_revision: u64,
    action: Action,
}

pub(super) struct PendingMutation {
    id: Uuid,
    session: Uuid,
    editor: Uuid,
    profile: Uuid,
    revision: u64,
    base_revision: Option<u64>,
    authorization: McpAuthorization,
    deadline: Instant,
    task: Option<MutationTask>,
    discard: bool,
    saved_revision: Option<u64>,
    save_request: Option<Value>,
    save_application: Option<Value>,
    reply: mpsc::SyncSender<Result<Option<(Snapshot, Option<Value>)>, String>>,
}

impl PendingMutation {
    pub(super) fn unclaimed_by(&self, owner: &str) -> bool {
        self.authorization.client() == owner && self.task.is_some()
    }

    pub(super) fn claimed_for(&self, session: Uuid) -> bool {
        self.session == session && self.task.is_none()
    }

    fn ready(&self, id: Uuid) -> bool {
        self.id == id && Instant::now() < self.deadline && self.task.is_some()
    }
}

impl EditorBridge {
    pub(crate) fn mutate<G>(
        &self,
        mutation: Mutation,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let app = self
            .desktop
            .get()
            .ok_or("The local Profiles window is unavailable.")?;
        self.mutate_with(
            mutation,
            request,
            authorization,
            authorize,
            |id, include| self.sample(Some(id), include),
            |id| {
                app.emit_to(
                    tauri::EventTarget::webview_window("main"),
                    EVENT,
                    json!({"requestId":id}),
                )
                .is_ok()
            },
        )
    }

    fn mutate_with<G>(
        &self,
        mutation: Mutation,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
        sample: impl FnOnce(Uuid, bool) -> Result<(u64, Snapshot), String>,
        emit: impl FnOnce(Uuid) -> bool,
    ) -> Result<Value, String> {
        let session = canonical_id(request, "sessionId")?;
        let revision = request["expectedEditorRevision"]
            .as_u64()
            .ok_or("Provide the exact Profiles editor revision.")?;
        let editor = Lease::owned(
            &mut self.lock().lease,
            authorization.client(),
            session,
            Instant::now(),
        )?
        .editor_id;
        let replace = matches!(mutation, Mutation::Change);
        let save = matches!(mutation, Mutation::Save);
        let discard = matches!(mutation, Mutation::Discard { .. });
        if save && canonical_id(request, "editorId")? != editor {
            return Err("The Profiles editor attachment changed.".into());
        }
        let (page, snapshot) = sample(editor, replace || save)?;
        if snapshot.editor_id != editor || snapshot.editor_revision != revision {
            return Err(
                "The mounted Profiles editor revision changed. Read the draft again.".into(),
            );
        }
        if snapshot.busy || (!discard && snapshot.read_only) {
            return Err("The mounted Profiles editor is busy or read-only.".into());
        }
        let save_request = if save {
            if snapshot.conflict || !snapshot.dirty {
                return Err(
                    "Save requires a changed Profiles draft without a saved revision conflict."
                        .into(),
                );
            }
            let draft = snapshot
                .draft
                .as_ref()
                .filter(|draft| draft.document["id"] == json!(snapshot.profile_id))
                .ok_or("The mounted Profiles editor did not provide its exact draft.")?;
            if request.get("expectedSavedRevision") != Some(&json!(snapshot.base_revision)) {
                return Err(
                    "The Profiles saved base revision changed. Read the draft again.".into(),
                );
            }
            let command = match request["apply"].as_str() {
                Some("save-only") => "profile_draft_save",
                Some("replace-own-active") => "profile_editor_save",
                _ => return Err("Choose save-only or replace-own-active.".into()),
            };
            let owner = request
                .get("expectedActiveOwner")
                .ok_or("Provide the observed active owner or null.")?;
            Some(json!({"command":command,"document":draft.document,
                "expectedRevision":snapshot.base_revision,"assignments":draft.assignments,"expectedActiveOwner":owner}))
        } else {
            None
        };
        let (action, delta) = if let Mutation::Discard { allow_dirty } = mutation {
            if snapshot.dirty && !allow_dirty {
                return Err(
                    "Discarding this unsaved Profiles draft requires desktop approval.".into(),
                );
            }
            (Action::Discard { allow_dirty }, None)
        } else if save {
            (Action::Save, None)
        } else if replace {
            let draft = snapshot
                .draft
                .as_ref()
                .filter(|draft| draft.document["id"] == json!(snapshot.profile_id))
                .ok_or("The mounted Profiles editor did not provide its exact draft.")?;
            let (document, assignments) =
                apply_profile_editor_change(&draft.document, &draft.assignments, request)?;
            let delta = profile_editor_diff(
                &json!(draft),
                &json!({"document":document,"assignments":assignments}),
            );
            (
                Action::Replace {
                    document,
                    assignments,
                },
                Some(delta),
            )
        } else {
            let action = match request["action"].as_str() {
                Some("undo") if snapshot.can_undo => Action::Undo,
                Some("redo") if snapshot.can_redo => Action::Redo,
                _ => return Err("The requested Profiles history step is unavailable.".into()),
            };
            (action, None)
        };
        let id = Uuid::new_v4();
        let timeout = if save { SAVE_TIMEOUT } else { EDIT_TIMEOUT };
        let (reply, response) = mpsc::sync_channel(1);
        {
            let _authorized = authorize()?;
            let mut state = self.lock();
            if state.stopped
                || state.page != page
                || state.mutation.is_some()
                || state.opening.is_some()
            {
                return Err("The Profiles editor changed or is handling another edit.".into());
            }
            let now = Instant::now();
            let lease = Lease::owned(&mut state.lease, authorization.client(), session, now)?;
            if lease.editor_id != editor {
                return Err("The Profiles editor attachment changed.".into());
            }
            lease.touched = now;
            state.mutation = Some(PendingMutation {
                id,
                session,
                editor,
                revision,
                authorization,
                profile: snapshot.profile_id,
                base_revision: snapshot.base_revision,
                deadline: now + timeout,
                task: Some(MutationTask {
                    editor_id: editor,
                    expected_editor_revision: revision,
                    action,
                }),
                discard,
                saved_revision: save.then(|| {
                    snapshot
                        .base_revision
                        .map_or(1, |base| base.saturating_add(1))
                }),
                save_request,
                save_application: None,
                reply,
            });
        }
        let result = emit(id)
            .then(|| response.recv_timeout(timeout).ok())
            .flatten();
        let mut state = self.lock();
        if state
            .mutation
            .as_ref()
            .is_some_and(|pending| pending.id == id)
        {
            state.mutation = None;
        }
        drop(state);
        let Some((confirmed, application)) = result.ok_or(
            "The Profiles edit was not confirmed. Inspect the active draft before another edit.",
        )??
        else {
            return Ok(
                json!({"binding":"visible-editor","editorId":editor,"editorRevision":revision,
                "profileId":snapshot.profile_id,"sessionId":session,"discarded":true,
                "effects":{"saved":false,"applied":false}}),
            );
        };
        let mut result = confirmed.metadata();
        result["sessionId"] = json!(session);
        result["changed"] = json!(confirmed.editor_revision != revision);
        let applied = application
            .as_ref()
            .is_some_and(|value| value["state"] == "applied");
        result["effects"] = json!({"saved":application.is_some(),"applied":applied});
        if let Some(application) = application {
            result["saveApplication"] = application;
        }
        if let Some(delta) = delta {
            result["diff"] = delta;
        }
        Ok(result)
    }

    pub(crate) fn mutation_authorization(&self, id: Uuid) -> Option<McpAuthorization> {
        self.lock()
            .mutation
            .as_ref()
            .filter(|pending| pending.ready(id))
            .map(|pending| pending.authorization.clone())
    }

    pub(crate) fn take_mutation(&self, id: Uuid) -> Option<MutationTask> {
        let mut state = self.lock();
        let pending = state
            .mutation
            .as_ref()
            .filter(|pending| pending.ready(id))?;
        let session = pending.session;
        let editor = pending.editor;
        let owner = pending.authorization.client().to_owned();
        let now = Instant::now();
        let lease = Lease::owned(&mut state.lease, &owner, session, now).ok()?;
        if lease.editor_id != editor {
            return None;
        }
        lease.touched = now;
        state.mutation.as_mut()?.task.take()
    }

    pub(crate) fn admit_save(&self, id: Uuid) -> Result<(McpAuthorization, Value), String> {
        let unavailable = "The mounted Profiles save is unavailable.";
        let mut state = self.lock();
        let now = Instant::now();
        let pending = state
            .mutation
            .as_ref()
            .filter(|pending| pending.id == id && pending.task.is_none() && now < pending.deadline)
            .ok_or(unavailable)?;
        let (session, editor, authorization) = (
            pending.session,
            pending.editor,
            pending.authorization.clone(),
        );
        let lease = Lease::owned(&mut state.lease, authorization.client(), session, now)?;
        if lease.editor_id != editor {
            return Err(unavailable.into());
        }
        let request = state
            .mutation
            .as_mut()
            .and_then(|pending| pending.save_request.take())
            .ok_or(unavailable)?;
        Ok((authorization, request))
    }

    pub(crate) fn record_save(&self, id: Uuid, result: &Value) -> Result<(), String> {
        let mut state = self.lock();
        let pending = state
            .mutation
            .as_mut()
            .filter(|pending| {
                pending.id == id
                    && pending.saved_revision.is_some()
                    && pending.save_request.is_none()
            })
            .ok_or("The mounted Profiles save receipt expired. Inspect the saved profile.")?;
        if result["document"]["id"] != json!(pending.profile)
            || result["document"]["revision"].as_u64() != pending.saved_revision
            || !matches!(
                result["saveApplication"]["state"].as_str(),
                Some("saved" | "inactive" | "applied" | "failed")
            )
        {
            return Err("The native save did not return the exact committed revision.".into());
        }
        pending.save_application = Some(result["saveApplication"].clone());
        Ok(())
    }

    fn finish_mutation(&self, id: Uuid, snapshot: Option<Snapshot>, error: Option<String>) -> bool {
        let mut state = self.lock();
        let Some(pending) = state
            .mutation
            .as_ref()
            .filter(|pending| pending.id == id && pending.task.is_none())
        else {
            return false;
        };
        let response = match (snapshot, error) {
            (Some(snapshot), None)
                if !pending.discard
                    && snapshot.editor_id == pending.editor
                    && snapshot.profile_id == pending.profile
                    && snapshot.editor_revision >= pending.revision
                    && snapshot.base_revision
                        == pending.saved_revision.or(pending.base_revision)
                    && (pending.saved_revision.is_none()
                        || (pending.save_application.is_some()
                            && snapshot.editor_revision > pending.revision))
                    && snapshot.draft.is_none() =>
            {
                Ok(Some((snapshot, pending.save_application.clone())))
            }
            (None, None) if pending.discard => {
                if state
                    .lease
                    .as_ref()
                    .is_some_and(|lease| lease.session_id == pending.session)
                {
                    state.lease = None;
                }
                Ok(None)
            }
            (None, Some(error)) => Err(error.chars().take(320).collect()),
            _ => return false,
        };
        state
            .mutation
            .take()
            .is_some_and(|pending| pending.reply.try_send(response).is_ok())
    }
}

#[tauri::command]
pub(crate) async fn profile_editor_commit_save(
    window: WebviewWindow,
    request_id: Uuid,
) -> Result<Value, String> {
    require_main(&window)?;
    let gateway = window.state::<crate::NativeGateway>().0.clone();
    tauri::async_runtime::spawn_blocking(move || gateway.commit_profile_editor_save(request_id))
        .await
        .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn profile_editor_take_mutation(
    window: WebviewWindow,
    request_id: Uuid,
) -> Result<Option<MutationTask>, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .take_profile_editor_mutation(request_id)
}

#[tauri::command]
pub(crate) async fn profile_editor_mutation_result(
    window: WebviewWindow,
    request_id: Uuid,
    snapshot: Option<Snapshot>,
    error: Option<String>,
) -> Result<bool, String> {
    require_main(&window)?;
    Ok(window
        .state::<crate::NativeGateway>()
        .0
        .profile_editor
        .finish_mutation(request_id, snapshot, error))
}

#[cfg(test)]
mod tests;
