use super::*;

fn snapshot(editor_id: Uuid, editor_revision: u64, draft: bool) -> Snapshot {
    Snapshot {
        editor_id,
        editor_revision,
        kind: Kind::Widget,
        dirty: true,
        can_undo: true,
        can_redo: false,
        busy: false,
        draft: draft.then(|| json!({"title":"Unsaved", "blob":"x".repeat(CHUNK_BYTES + 30)})),
    }
}

fn submit(
    bridge: &EditorBridge,
    command: &str,
    owner: &str,
    request: Value,
    editor: Uuid,
    revision: u64,
) -> Result<Value, String> {
    bridge.request_with(
        command,
        owner,
        &request,
        || Ok(()),
        |expected, draft| {
            if expected.is_some_and(|expected| expected != editor) {
                return Err("The visible designer changed.".into());
            }
            let page = bridge.lock().page;
            Ok((page, snapshot(editor, revision, draft)))
        },
    )
}

#[test]
fn attachment_is_private_and_chunks_are_fenced_to_an_editor_revision() {
    let bridge = EditorBridge::default();
    let editor = Uuid::new_v4();
    let attach = |owner, revision| {
        submit(
            &bridge,
            "designer_editor_attach",
            owner,
            json!({"editorId":editor,"expectedEditorRevision":revision}),
            editor,
            3,
        )
    };
    let status = submit(
        &bridge,
        "designer_editor_status",
        "other",
        json!({}),
        editor,
        3,
    )
    .unwrap();
    assert_eq!(status["attached"], false);
    assert!(status.get("draft").is_none());
    assert!(attach("owner", 2).is_err());
    let first = attach("owner", 3).unwrap();
    let session = &first["sessionId"];
    assert_eq!(attach("owner", 3).unwrap()["sessionId"], session.clone());
    assert!(attach("other", 3).is_err());

    let inspect = |owner, offset, expected, actual| {
        submit(
            &bridge,
            "designer_editor_inspect",
            owner,
            json!({"sessionId":session,"offset":offset,"expectedEditorRevision":expected}),
            editor,
            actual,
        )
    };
    assert!(inspect("other", 0, None, 3).is_err());
    let chunk = inspect("owner", 0, None, 3).unwrap();
    let offset = chunk["nextOffset"].as_u64().unwrap();
    assert_eq!(offset, CHUNK_BYTES as u64);
    assert!(inspect("owner", offset, None, 3).is_err());
    assert!(inspect("owner", offset, Some(3), 4).is_err());
    let last = inspect("owner", offset, Some(3), 3).unwrap();
    assert!(last["nextOffset"].is_null());
    let decode = |chunk: Value| STANDARD.decode(chunk["base64"].as_str().unwrap()).unwrap();
    let draft: Value = serde_json::from_slice(&[decode(chunk), decode(last)].concat()).unwrap();
    assert_eq!(draft["title"], "Unsaved");
    assert!(submit(
        &bridge,
        "designer_editor_release",
        "other",
        json!({"sessionId":session}),
        editor,
        3
    )
    .is_err());
    assert_eq!(
        submit(
            &bridge,
            "designer_editor_release",
            "owner",
            json!({"sessionId":session}),
            editor,
            3
        )
        .unwrap()["released"],
        true
    );
    assert!(inspect("owner", 0, None, 3).is_err());
}

#[test]
fn page_change_revocation_and_idle_expiry_fence_prior_attachments() {
    let bridge = EditorBridge::default();
    let editor = Uuid::new_v4();
    let attach = |editor| {
        submit(
            &bridge,
            "designer_editor_attach",
            "owner",
            json!({"editorId":editor,"expectedEditorRevision":0}),
            editor,
            0,
        )
        .unwrap()
    };
    let inspect = |session, editor| {
        submit(
            &bridge,
            "designer_editor_inspect",
            "owner",
            json!({"sessionId":session}),
            editor,
            0,
        )
    };
    let session = attach(editor)["sessionId"].clone();
    assert!(inspect(&session, Uuid::new_v4()).is_err());
    bridge.page_started("profile-activation");
    assert!(inspect(&session, editor).is_ok());
    bridge.page_started("main");
    assert!(inspect(&session, editor).is_err());
    let session = attach(editor)["sessionId"].clone();
    bridge.retire_owner("other");
    assert!(inspect(&session, editor).is_ok());
    bridge.retire_owner("owner");
    assert!(inspect(&session, editor).is_err());
    let session = attach(editor)["sessionId"].clone();
    {
        let mut state = bridge.lock();
        let expiry = state.lease.as_ref().unwrap().touched + LEASE_IDLE;
        assert!(state.lease(expiry - Duration::from_millis(1)).is_some());
        assert!(state.lease(expiry).is_none());
    }
    assert!(inspect(&session, editor).is_err());
    let session = attach(editor)["sessionId"].clone();
    bridge.shutdown();
    assert!(inspect(&session, editor).is_err());
}

#[test]
fn a_response_can_only_complete_its_exact_pending_request_once() {
    let bridge = EditorBridge::default();
    let id = Uuid::new_v4();
    let (sender, receiver) = mpsc::sync_channel(1);
    bridge.lock().pending.insert(id, sender);
    assert!(!bridge.answer(Uuid::new_v4(), None));
    assert!(bridge.answer(id, None));
    assert!(receiver.try_recv().unwrap().is_none());
    assert!(!bridge.answer(id, None));
}

#[test]
fn older_editor_sample_cannot_replace_an_attachment_committed_during_sampling() {
    let bridge = EditorBridge::default();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    let mut newer = None;
    let result = bridge.request_with(
        "designer_editor_attach",
        "first owner",
        &json!({"editorId":first,"expectedEditorRevision":0}),
        || Ok(()),
        |_, _| {
            newer = Some(
                submit(
                    &bridge,
                    "designer_editor_attach",
                    "second owner",
                    json!({"editorId":second,"expectedEditorRevision":0}),
                    second,
                    0,
                )
                .unwrap()["sessionId"]
                    .clone(),
            );
            Ok((0, snapshot(first, 0, false)))
        },
    );
    assert!(result.is_err());
    assert!(submit(
        &bridge,
        "designer_editor_inspect",
        "second owner",
        json!({"sessionId":newer.unwrap()}),
        second,
        0,
    )
    .is_ok());
}

#[test]
fn missing_desktop_and_page_reload_fail_without_creating_an_attachment() {
    let bridge = EditorBridge::default();
    let editor = Uuid::new_v4();
    let args = json!({"editorId":editor,"expectedEditorRevision":0});
    assert!(bridge
        .request("designer_editor_attach", "owner", &args, || Ok(()))
        .unwrap_err()
        .contains("local designer window"));
    let result = bridge.request_with(
        "designer_editor_attach",
        "owner",
        &args,
        || Ok(()),
        |_, _| {
            bridge.page_started("main");
            Ok((0, snapshot(editor, 0, false)))
        },
    );
    assert!(result.unwrap_err().contains("window changed"));
    assert!(bridge.lock().lease.is_none());
}

#[test]
fn recording_an_attachment_checks_authorization_after_the_webview_answers() {
    let bridge = EditorBridge::default();
    let editor = Uuid::new_v4();
    let result: Result<Value, String> = bridge.request_with(
        "designer_editor_attach",
        "owner",
        &json!({"editorId":editor,"expectedEditorRevision":0}),
        || Err::<(), _>("Credential revoked".into()),
        |_, _| Ok((0, snapshot(editor, 0, false))),
    );
    assert_eq!(result.unwrap_err(), "Credential revoked");
    assert!(bridge.lock().lease.is_none());
}
