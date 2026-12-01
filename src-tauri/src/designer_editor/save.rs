use super::save_publish::SavePublication;
use super::*;
use crate::gateways::McpAuthorization;
use serde::Serialize;

pub(crate) mod commands;
mod workspace;
use workspace::validate_workspace;

const EVENT: &str = "designer-editor-save";
const SAVE_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
enum Action {
    Prepare,
    Save,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Target {
    kind: String,
    motion: bool,
    audio: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    width: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    height: Option<u16>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Build {
    artifact_hash: String,
    target: Target,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_host_token: Option<String>,
}

impl Build {
    fn parse(value: Value, kind: Kind) -> Result<Self, String> {
        let build: Self = serde_json::from_value(value).map_err(|error| error.to_string())?;
        let valid_dimensions = match kind {
            Kind::Widget => [build.target.width, build.target.height]
                .into_iter()
                .all(|dimension| dimension.is_some_and(|size| (1..=2048).contains(&size))),
            Kind::Panel => build.target.width.is_none() && build.target.height.is_none(),
        };
        let valid_token = match kind {
            Kind::Widget => build.expected_host_token.is_none(),
            Kind::Panel => build.expected_host_token.as_ref().is_some_and(|token| {
                !token.is_empty()
                    && token.len() <= 128
                    && token.bytes().all(|byte| byte.is_ascii_graphic())
            }),
        };
        let valid_hash = build
            .artifact_hash
            .strip_prefix("sha256:")
            .is_some_and(|hash| {
                hash.len() == 64
                    && hash
                        .bytes()
                        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            });
        if !valid_dimensions || !valid_token || !valid_hash || build.target.kind != "browser" {
            return Err(
                "The designer build hash, browser target, or host token is invalid.".into(),
            );
        }
        Ok(build)
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaveTask {
    kind: Action,
    editor_id: Uuid,
    expected_editor_revision: u64,
    expected_workspace_revision: u64,
    expected_library_revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    expected_build: Option<Build>,
}

pub(super) struct PendingSave {
    id: Uuid,
    page: u64,
    session: Uuid,
    authorization: McpAuthorization,
    snapshot: Snapshot,
    task: SaveTask,
    deadline: Instant,
    claimed: bool,
    receipt: Option<Value>,
    publication: Option<SavePublication>,
    publishing: bool,
    selection_attempted: bool,
    selection_error: Option<String>,
    sender: mpsc::SyncSender<Result<Value, String>>,
}

impl PendingSave {
    pub(super) fn uncommitted(&self) -> bool {
        self.receipt.is_none()
    }

    pub(super) fn uncommitted_for(&self, owner: &str) -> bool {
        self.authorization.client() == owner && self.uncommitted()
    }

    pub(super) fn window_closed(&self) {
        if let Some(receipt) = self.committed(None, Some("The designer window closed during Save."))
        {
            let _ = self.sender.try_send(Ok(receipt));
        }
    }

    fn live(&self, id: Uuid, page: u64) -> bool {
        self.id == id && self.page == page && Instant::now() < self.deadline
    }

    fn base(&self, revision: u64, library: u64) -> Value {
        json!({"editorId":self.snapshot.editor_id, "editorRevision":self.snapshot.editor_revision,
            "sessionId":self.session, "kind":self.snapshot.kind, "revision":revision, "libraryRevision":library})
    }

    fn prepared(&self, result: Value) -> Result<Value, String> {
        if result["editorId"] != json!(self.snapshot.editor_id)
            || result["editorRevision"].as_u64() != Some(self.snapshot.editor_revision)
            || result["kind"] != json!(self.snapshot.kind)
        {
            return Err("The mounted designer changed during compilation.".into());
        }
        let mut build = json!({"artifactHash":result["artifactHash"],"target":result["target"]});
        if let Some(token) = result.get("expectedHostToken") {
            build["expectedHostToken"] = token.clone();
        }
        let mut data = self.base(
            self.task.expected_workspace_revision,
            self.task.expected_library_revision,
        );
        data["expectedBuild"] = json!(Build::parse(build, self.snapshot.kind)?);
        Ok(data)
    }

    fn committed(&self, result: Option<&Value>, error: Option<&str>) -> Option<Value> {
        let mut receipt = self.receipt.clone()?;
        let result = result.filter(|result| result["editorId"] == json!(self.snapshot.editor_id));
        if let Some(revision) = result
            .and_then(|result| result["editorRevision"].as_u64())
            .filter(|revision| *revision >= self.snapshot.editor_revision)
        {
            receipt["editorRevision"] = json!(revision);
        }
        if let Some(publication) = &self.publication {
            let message = self
                .selection_error
                .as_deref()
                .or(error)
                .or_else(|| result.and_then(|result| result["selection"]["message"].as_str()));
            receipt["selection"] = match publication.selection() {
                Some(selection) => {
                    let mut selected = json!({"state":"committed"});
                    if let Some(application) = selection.get("panelSaveApplication") {
                        selected["application"] = json!({"state":application["state"]});
                        if let Some(error) = application["error"].as_str() {
                            selected["application"]["error"] = json!(bounded(error));
                        }
                    }
                    selected
                }
                None if self.selection_attempted && self.selection_error.is_none() => {
                    json!({"state":"uncertain","message":bounded(message.unwrap_or("The companion host did not confirm the selection."))})
                }
                None => {
                    json!({"state":"failed","message":bounded(message.unwrap_or("Companion selection did not reach commit."))})
                }
            };
        }
        Some(receipt)
    }
}

fn bounded(message: &str) -> String {
    message.chars().take(320).collect()
}

impl EditorBridge {
    pub(crate) fn save_request<G>(
        &self,
        command: &str,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let app = self
            .desktop
            .get()
            .ok_or("The local designer window is unavailable.")?;
        self.save_request_with(
            command,
            request,
            authorization,
            authorize,
            |editor, include| self.sample(Some(editor), include),
            |id| {
                app.emit_to(
                    tauri::EventTarget::webview_window("main"),
                    EVENT,
                    json!({"requestId":id}),
                )
                .map_err(|error| error.to_string())
            },
        )
    }

    fn save_request_with<G>(
        &self,
        command: &str,
        request: &Value,
        authorization: McpAuthorization,
        authorize: impl FnOnce() -> Result<G, String>,
        sample: impl FnOnce(Uuid, bool) -> Result<(u64, Snapshot), String>,
        emit: impl FnOnce(Uuid) -> Result<(), String>,
    ) -> Result<Value, String> {
        let session = canonical_id(request, "sessionId")?;
        let editor = self
            .lock()
            .owned(authorization.client(), session, Instant::now())?
            .editor_id;
        let action = if command == "designer_editor_prepare_save" {
            Action::Prepare
        } else {
            Action::Save
        };
        let (page, snapshot) = sample(editor, action == Action::Save)?;
        let expected = |key: &str| {
            request[key]
                .as_u64()
                .ok_or_else(|| format!("Provide an exact {key}."))
        };
        let task = SaveTask {
            kind: action,
            editor_id: editor,
            expected_editor_revision: expected("expectedEditorRevision")?,
            expected_workspace_revision: expected("expectedWorkspaceRevision")?,
            expected_library_revision: expected("expectedLibraryRevision")?,
            expected_build: (action == Action::Save)
                .then(|| Build::parse(request["expectedBuild"].clone(), snapshot.kind))
                .transpose()?,
        };
        let id = Uuid::new_v4();
        let (sender, receiver) = mpsc::sync_channel(1);
        {
            let _guard = authorize()?;
            let mut state = self.lock();
            if state.stopped
                || state.page != page
                || state.edit.is_some()
                || state.open.is_some()
                || state.save.is_some()
            {
                return Err(
                    "The mounted designer changed or is handling another editor operation.".into(),
                );
            }
            let now = Instant::now();
            let lease = state.owned(authorization.client(), session, now)?;
            if editor != lease.editor_id
                || editor != snapshot.editor_id
                || snapshot.editor_revision != task.expected_editor_revision
                || snapshot.busy
            {
                return Err(
                    "The mounted designer changed or is busy. Inspect it again before saving."
                        .into(),
                );
            }
            lease.touched = now;
            state.save = Some(PendingSave {
                id,
                page,
                session,
                authorization,
                snapshot,
                task,
                deadline: now + SAVE_TIMEOUT,
                claimed: false,
                receipt: None,
                publication: None,
                publishing: false,
                selection_attempted: false,
                selection_error: None,
                sender,
            });
        }
        let delivery = emit(id).and_then(|()| {
            receiver
                .recv_timeout(SAVE_TIMEOUT)
                .map_err(|_| "The Cockpit designer did not confirm the save request.".to_string())
        });
        let mut state = self.lock();
        let pending = if state.save.as_ref().is_some_and(|pending| pending.id == id) {
            state.save.take()
        } else {
            None
        };
        match delivery {
            Ok(result) => result,
            Err(error) => pending
                .and_then(|pending| pending.committed(None, Some(&error)))
                .ok_or(error),
        }
    }

    pub(crate) fn save_authorization(&self, id: Uuid) -> Option<McpAuthorization> {
        let state = self.lock();
        state
            .save
            .as_ref()
            .filter(|pending| !state.stopped && pending.live(id, state.page))
            .map(|pending| pending.authorization.clone())
    }

    pub(crate) fn take_save(&self, id: Uuid) -> Option<SaveTask> {
        let mut state = self.lock();
        if state.stopped {
            return None;
        }
        let pending = state
            .save
            .as_ref()
            .filter(|pending| pending.live(id, state.page) && !pending.claimed)?;
        let owner = pending.authorization.client().to_owned();
        let session = pending.session;
        let now = Instant::now();
        state.owned(&owner, session, now).ok()?.touched = now;
        let pending = state.save.as_mut()?;
        pending.claimed = true;
        Some(SaveTask {
            expected_build: pending.task.expected_build.clone(),
            ..pending.task
        })
    }

    pub(crate) fn commit_save(
        &self,
        id: Uuid,
        workspace: Value,
        write: impl FnOnce(Value) -> Result<Value, String>,
    ) -> Result<Value, String> {
        let mut state = self.lock();
        if state.stopped {
            return Err("The local designer window has stopped.".into());
        }
        let page = state.page;
        let pending = state
            .save
            .as_mut()
            .filter(|pending| pending.live(id, page) && pending.claimed && pending.uncommitted())
            .ok_or("The mounted designer save is unavailable or already committed.")?;
        let build = pending
            .task
            .expected_build
            .as_ref()
            .ok_or("Prepare Save cannot write the workspace.")?;
        let draft = pending
            .snapshot
            .draft
            .as_ref()
            .ok_or("The mounted designer did not provide its draft.")?;
        let publication = validate_workspace(&workspace, pending.snapshot.kind, draft, build)?;
        let saved = write(
            json!({"command":"designer_workspace_write", "clientId":pending.authorization.client(),
            "expectedRevision":pending.task.expected_workspace_revision,
            "expectedLibraryRevision":pending.task.expected_library_revision,"value":workspace}),
        )?;
        let mut receipt = pending.base(
            saved["revision"]
                .as_u64()
                .expect("native workspace revision"),
            saved["libraryRevision"]
                .as_u64()
                .expect("native library revision"),
        );
        receipt["artifactHash"] = json!(build.artifact_hash);
        pending.receipt = Some(receipt);
        if let Some(publication) = publication {
            let token = build
                .expected_host_token
                .clone()
                .expect("validated panel host token");
            pending.publication = Some(SavePublication::new(publication, token));
        } else {
            state.lease = None;
        }
        Ok(saved)
    }

    pub(crate) fn admit_save_companion(
        &self,
        id: Uuid,
        command: &str,
        payload: &Value,
    ) -> Result<McpAuthorization, String> {
        let mut state = self.lock();
        if state.stopped {
            return Err("The local designer window has stopped.".into());
        }
        let page = state.page;
        let pending = state
            .save
            .as_mut()
            .filter(|pending| pending.live(id, page) && !pending.publishing)
            .ok_or("The mounted designer publication is unavailable or busy.")?;
        let publication = pending
            .publication
            .as_ref()
            .ok_or("The panel workspace has not been saved.")?;
        publication.admit(command, payload)?;
        pending.publishing = true;
        if command == "companion_publish_commit" {
            pending.selection_attempted = true;
            pending.selection_error = None;
        }
        Ok(pending.authorization.clone())
    }

    pub(crate) fn record_save_companion(
        &self,
        id: Uuid,
        command: &str,
        payload: &Value,
        response: &Value,
    ) -> Result<(), String> {
        let mut state = self.lock();
        let pending = state
            .save
            .as_mut()
            .filter(|pending| pending.id == id && pending.publishing)
            .ok_or("The mounted designer publication is unavailable.")?;
        pending.publishing = false;
        if response["ok"] == true {
            let publication = pending
                .publication
                .as_mut()
                .expect("admitted panel publication");
            publication.record(command, payload, &response["state"]["companions"])?;
        } else if command == "companion_publish_commit" {
            pending.selection_error = response["error"].as_str().map(bounded);
        }
        Ok(())
    }

    pub(crate) fn finish_save(
        &self,
        id: Uuid,
        result: Option<Value>,
        error: Option<String>,
    ) -> bool {
        let state = self.lock();
        let Some(pending) = state.save.as_ref().filter(|pending| {
            pending.id == id
                && pending.claimed
                && !pending.publishing
                && (!pending.uncommitted() || (!state.stopped && pending.live(id, state.page)))
        }) else {
            return false;
        };
        let outcome = if let Some(committed) = pending.committed(result.as_ref(), error.as_deref())
        {
            Ok(committed)
        } else if let Some(error) = error {
            Err(bounded(&error))
        } else if pending.task.kind == Action::Prepare {
            result
                .ok_or_else(|| "The Cockpit designer did not return a prepared build.".into())
                .and_then(|result| pending.prepared(result))
        } else {
            Err("The Cockpit designer did not commit the workspace.".into())
        };
        pending.sender.try_send(outcome).is_ok()
    }
}

#[cfg(test)]
mod tests;
