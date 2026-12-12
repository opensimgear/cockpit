use super::*;
use crate::mounted_editor::LEASE_IDLE;

const OWNER: &str = "profile-client";

fn snapshot(editor: Uuid, revision: u64, include: bool) -> Snapshot {
    let profile = Uuid::nil();
    Snapshot {
        editor_id: editor,
        editor_revision: revision,
        profile_id: profile,
        base_revision: None,
        dirty: true,
        busy: false,
        read_only: false,
        conflict: false,
        can_undo: true,
        can_redo: false,
        draft: include.then(|| Draft {
            document: json!({"id":profile,"name":"Mounted profile","data":"x".repeat(CHUNK_BYTES)}),
            assignments: vec![json!({"resourceId":"controller"})],
        }),
    }
}

fn request(
    bridge: &EditorBridge,
    command: &str,
    owner: &str,
    args: &Value,
    editor: Uuid,
    revision: u64,
) -> Result<Value, String> {
    bridge.request_with(
        command,
        owner,
        args,
        || Ok(()),
        |expected, include| {
            assert!(expected.is_none() || expected == Some(editor));
            Ok((0, snapshot(editor, revision, include)))
        },
    )
}

#[test]
fn profile_editor_exposes_metadata_and_fences_attached_document_pages() {
    let bridge = EditorBridge::default();
    let editor = Uuid::new_v4();
    let get = |command: &str, owner: &str, args: &Value, revision| {
        request(&bridge, command, owner, args, editor, revision)
    };
    let status = get("profile_editor_status", OWNER, &json!({}), 2).unwrap();
    assert_eq!(status["binding"], "visible-editor");
    assert_eq!(status["attached"], false);
    assert!(status["baseRevision"].is_null());
    assert!(status.get("draft").is_none());
    assert!(status.get("sessionId").is_none());
    let attach = json!({"editorId":editor,"expectedEditorRevision":2});
    assert!(get("profile_editor_attach", OWNER, &attach, 3).is_err());
    let attachment = get("profile_editor_attach", OWNER, &attach, 2).unwrap();
    assert_eq!(
        get("profile_editor_attach", OWNER, &attach, 2).unwrap(),
        attachment
    );
    assert!(get("profile_editor_attach", "outsider", &attach, 2).is_err());
    assert_eq!(
        get("profile_editor_status", "outsider", &json!({}), 2).unwrap()["attached"],
        true
    );
    let session = &attachment["sessionId"];
    let initial = json!({"sessionId":session});
    assert!(get("profile_editor_read", "outsider", &initial, 2).is_err());
    let first = get("profile_editor_read", OWNER, &initial, 2).unwrap();
    assert_eq!(first["nextOffset"], CHUNK_BYTES);
    let mut next = json!({"sessionId":session,"offset":CHUNK_BYTES,"expectedEditorRevision":2});
    assert!(get("profile_editor_read", OWNER, &next, 2)
        .unwrap_err()
        .contains("content changed"));
    next["expectedDraftHash"] = first["draftHash"].clone();
    assert!(get("profile_editor_read", OWNER, &next, 3)
        .unwrap_err()
        .contains("revision changed"));
    let last = get("profile_editor_read", OWNER, &next, 2).unwrap();
    assert!(last["nextOffset"].is_null());
    let bytes = |part: &Value| STANDARD.decode(part["base64"].as_str().unwrap()).unwrap();
    let document = [bytes(&first), bytes(&last)].concat();
    assert_eq!(digest(&document), first["draftHash"]);
    assert_eq!(
        document.len(),
        first["byteLength"].as_u64().unwrap() as usize
    );
    let parsed: Value = serde_json::from_slice(&document).unwrap();
    assert_eq!(parsed["document"]["name"], "Mounted profile");
    assert_eq!(
        last["documentHash"],
        digest(&serde_json::to_vec(&parsed["document"]).unwrap())
    );
    assert_eq!(
        last["assignmentsHash"],
        digest(&serde_json::to_vec(&parsed["assignments"]).unwrap())
    );
    assert!(get("profile_editor_release", "outsider", &initial, 2).is_err());
    assert_eq!(
        get("profile_editor_release", OWNER, &initial, 2).unwrap()["released"],
        true
    );
    assert!(get("profile_editor_read", OWNER, &initial, 2).is_err());
}

#[test]
fn profile_editor_lease_expires_and_reload_replacement_and_revocation_fence_reads() {
    let bridge = EditorBridge::default();
    assert!(bridge
        .request("profile_editor_status", OWNER, &json!({}), || Ok(()))
        .unwrap_err()
        .contains("local Profiles window"));
    let editor = Uuid::new_v4();
    let attach = json!({"editorId":editor,"expectedEditorRevision":1});
    let attached = || request(&bridge, "profile_editor_attach", OWNER, &attach, editor, 1).unwrap();
    let first = attached();
    let read = json!({"sessionId":first["sessionId"]});
    let sampled = |id: Option<Uuid>, _| Ok((0, snapshot(id.unwrap_or(editor), 1, true)));
    assert!(bridge
        .request_with(
            "profile_editor_read",
            OWNER,
            &read,
            || Err::<(), _>("revoked".into()),
            sampled
        )
        .is_err());
    assert!(bridge
        .request_with(
            "profile_editor_read",
            OWNER,
            &read,
            || Ok(()),
            |_, _| Ok((0, snapshot(Uuid::new_v4(), 1, true)))
        )
        .is_err());
    {
        let mut state = bridge.lock();
        let expiry = state.lease.as_ref().unwrap().touched + LEASE_IDLE;
        let before = expiry - std::time::Duration::from_millis(1);
        assert!(Lease::current(&mut state.lease, before).is_some());
        assert!(Lease::current(&mut state.lease, expiry).is_none());
    }
    assert!(request(&bridge, "profile_editor_read", OWNER, &read, editor, 1).is_err());
    let second = attached();
    assert_ne!(second["sessionId"], first["sessionId"]);
    bridge.retire_owner("unrelated");
    assert!(bridge.lock().lease.is_some());
    bridge.retire_owner(OWNER);
    assert!(bridge.lock().lease.is_none());
    attached();
    bridge.page_started("profile-progress");
    assert!(bridge.lock().lease.is_some());
    bridge.page_started("main");
    assert!(bridge.lock().lease.is_none());
    assert!(bridge
        .request_with("profile_editor_attach", OWNER, &attach, || Ok(()), sampled)
        .is_err());
    bridge.shutdown();
    assert!(bridge
        .request_with(
            "profile_editor_status",
            OWNER,
            &json!({}),
            || Ok(()),
            |_, _| Ok((1, snapshot(editor, 1, false)))
        )
        .is_err());
}
