use super::*;
use crate::gateways::GatewayManager;
use sha2::{Digest, Sha256};

fn fixture() -> (GatewayManager, McpAuthorization, Uuid, Uuid) {
    let gateway = GatewayManager::mcp_test_manager();
    gateway.mcp_authorize_client("designer-test", true);
    let authorization = gateway.mcp_approval_authorization("designer-test").unwrap();
    let editor = Uuid::new_v4();
    let session = gateway
        .designer_editor
        .lock()
        .attach("designer-test", editor, None, Instant::now())
        .unwrap();
    (gateway, authorization, editor, session)
}

fn report(editor: Uuid, revision: u64) -> Snapshot {
    serde_json::from_value(json!({"editorId":editor,"editorRevision":revision,
        "kind":"widget","dirty":true,"canUndo":true,"canRedo":false,"busy":false}))
    .unwrap()
}

#[test]
fn renderer_can_claim_and_finish_only_the_exact_live_edit_once() {
    let (gateway, authorization, editor, session) = fixture();
    let bridge = &gateway.designer_editor;
    let request = json!({"sessionId":session,"expectedEditorRevision":7,"edit":{"kind":"undo"}});
    let (id, _, response) = bridge
        .enqueue_edit(
            "designer-test",
            &request,
            authorization.clone(),
            None,
            || Ok(()),
        )
        .unwrap();
    assert!(bridge
        .enqueue_edit("designer-test", &request, authorization, None, || Ok(()))
        .is_err());
    assert!(!bridge.finish_edit(id, Some(report(editor, 8)), None));
    assert!(gateway
        .take_designer_edit(Uuid::new_v4())
        .unwrap()
        .is_none());
    let task = gateway.take_designer_edit(id).unwrap().unwrap();
    assert_eq!(task.editor_id, editor);
    assert_eq!(task.expected_editor_revision, 7);
    assert!(matches!(task.edit, Edit::Undo));
    assert!(gateway.take_designer_edit(id).unwrap().is_none());
    let release = json!({"sessionId":session});
    assert!(bridge
        .request("designer_editor_release", "designer-test", &release, || Ok(
            ()
        ))
        .unwrap_err()
        .contains("finishing an admitted edit"));
    assert!(!bridge.finish_edit(id, Some(report(Uuid::new_v4(), 8)), None));
    assert!(!bridge.finish_edit(id, Some(report(editor, 6)), None));
    assert!(bridge.finish_edit(id, Some(report(editor, 8)), None));
    assert_eq!(response.try_recv().unwrap().unwrap().editor_revision, 8);
    assert!(!bridge.finish_edit(id, Some(report(editor, 9)), None));
    assert_eq!(
        bridge
            .request("designer_editor_release", "designer-test", &release, || Ok(
                ()
            ))
            .unwrap()["released"],
        true
    );
}

#[test]
fn revoked_expired_and_unowned_edits_cannot_be_claimed() {
    let (gateway, authorization, _, session) = fixture();
    let bridge = &gateway.designer_editor;
    let request = json!({"sessionId":session,"expectedEditorRevision":0,"edit":{"kind":"redo"}});
    assert!(bridge
        .enqueue_edit("other", &request, authorization.clone(), None, || Ok(()))
        .is_err());
    let (id, _, response) = bridge
        .enqueue_edit(
            "designer-test",
            &request,
            authorization.clone(),
            None,
            || Ok(()),
        )
        .unwrap();
    bridge.lock().edit.as_mut().unwrap().deadline = Instant::now();
    assert!(gateway.take_designer_edit(id).unwrap().is_none());
    bridge.page_started("main");
    assert!(response.try_recv().is_err());
    let session = bridge
        .lock()
        .attach("designer-test", Uuid::new_v4(), None, Instant::now())
        .unwrap();
    let request = json!({"sessionId":session,"expectedEditorRevision":0,"edit":{"kind":"undo"}});
    let (id, _, response) = bridge
        .enqueue_edit("designer-test", &request, authorization, None, || Ok(()))
        .unwrap();
    gateway.mcp_authorize_client("designer-test", false);
    assert!(gateway.take_designer_edit(id).is_err() || bridge.edit_authorization(id).is_none());
    assert!(response.try_recv().is_err());
}

#[test]
fn uploaded_replacements_are_hash_checked_private_and_revocable() {
    let bridge = EditorBridge::default();
    let owner = "writer";
    let draft = br#"{"id":"toggle","title":"Edited"}"#;
    let hash = format!("sha256:{:x}", Sha256::digest(draft));
    let reserve = json!({"byteLength":draft.len(),"expectedHash":hash});
    assert!(bridge
        .edit_upload("designer_editor_upload_begin", owner, &reserve, || Err::<
            (),
            _,
        >(
            "revoked".into()
        ))
        .is_err());
    let begin = bridge
        .edit_upload("designer_editor_upload_begin", owner, &reserve, || Ok(()))
        .unwrap();
    let id = &begin["uploadId"];
    let edit = json!({"kind":"replace","uploadId":id});
    assert!(bridge.decode_edit(owner, &edit).is_err());
    let chunk = json!({"uploadId":id,"offset":0,"base64":STANDARD.encode(draft)});
    assert!(bridge
        .edit_upload("designer_editor_upload_chunk", "other", &chunk, || Ok(()))
        .is_err());
    let completed = bridge
        .edit_upload("designer_editor_upload_chunk", owner, &chunk, || Ok(()))
        .unwrap();
    assert_eq!(completed["complete"], true);
    assert_eq!(
        bridge
            .edit_upload("designer_editor_upload_chunk", owner, &chunk, || Ok(()))
            .unwrap(),
        completed
    );
    assert!(
        matches!(bridge.decode_edit(owner, &edit).unwrap(), Edit::Replace { draft } if draft["title"] == "Edited")
    );
    assert!(bridge.decode_edit("other", &edit).is_err());
    assert!(bridge
        .decode_edit(owner, &json!({"kind":"replace","uploadId":id,"draft":{}}))
        .is_err());
    assert!(bridge
        .decode_edit(owner, &json!({"kind":"replace","draft":[]}))
        .is_err());
    bridge.retire_owner(owner);
    assert!(bridge.decode_edit(owner, &edit).is_err());
}

#[test]
fn renderer_validation_failure_and_failed_delivery_leave_the_ticket_slot_available() {
    let (gateway, authorization, editor, session) = fixture();
    let bridge = &gateway.designer_editor;
    let request = json!({"sessionId":session,"expectedEditorRevision":0,"edit":{"kind":"replace","draft":{"id":"fixture"}}});
    let run = |complete: fn(&EditorBridge, Uuid, Uuid) -> bool| {
        bridge.exchange_edit(
            "designer-test",
            &request,
            authorization.clone(),
            None,
            || Ok(()),
            |id| complete(bridge, id, editor),
        )
    };
    assert!(run(|_, _, _| false).unwrap_err().contains("not confirmed"));
    let failure = run(|bridge, id, _| {
        assert!(bridge.take_edit(id).is_some());
        bridge.finish_edit(id, None, Some("Validation failed".into()))
    });
    assert_eq!(failure.unwrap_err(), "Validation failed");
    let completed = run(|bridge, id, editor| {
        assert!(bridge.take_edit(id).is_some());
        bridge.finish_edit(id, Some(report(editor, 1)), None)
    })
    .unwrap();
    assert_eq!(completed["editorRevision"], 1);
    assert_eq!(completed["sessionId"], session.to_string());
}

#[test]
fn discard_ticket_and_acknowledgement_are_exact_and_retire_the_matched_lease() {
    let (gateway, authorization, editor, session) = fixture();
    let bridge = &gateway.designer_editor;
    let request = json!({"sessionId":session,"expectedEditorRevision":4,
        "edit":{"kind":"discard","approvedDirty":true}});
    assert!(bridge
        .decode_edit("designer-test", &request["edit"])
        .is_err());
    let (id, _, response) = bridge
        .enqueue_edit("designer-test", &request, authorization, Some(true), || {
            Ok(())
        })
        .unwrap();
    let task = gateway.take_designer_edit(id).unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(task).unwrap()["edit"],
        json!({"kind":"discard","approvedDirty":true})
    );
    assert!(!bridge.finish_edit(id, Some(report(editor, 5)), None));
    assert!(bridge
        .lock()
        .owned("designer-test", session, Instant::now())
        .is_ok());
    assert!(bridge.finish_edit(id, Some(report(editor, 4)), None));
    assert_eq!(response.try_recv().unwrap().unwrap().editor_revision, 4);
    assert!(bridge
        .lock()
        .owned("designer-test", session, Instant::now())
        .is_err());
}

#[test]
fn unconfirmed_discard_keeps_its_session_and_expired_approval_cannot_be_claimed() {
    let (gateway, authorization, _editor, session) = fixture();
    let bridge = &gateway.designer_editor;
    let request = json!({"sessionId":session,"expectedEditorRevision":0});
    let (id, _, response) = bridge
        .enqueue_edit(
            "designer-test",
            &request,
            authorization.clone(),
            Some(false),
            || Ok(()),
        )
        .unwrap();
    let task = gateway.take_designer_edit(id).unwrap().unwrap();
    assert!(matches!(
        task.edit,
        Edit::Discard {
            approved_dirty: false
        }
    ));
    assert!(bridge.finish_edit(id, None, Some("Dirty draft requires review".into())));
    assert!(response.try_recv().unwrap().is_err());
    assert!(bridge
        .lock()
        .owned("designer-test", session, Instant::now())
        .is_ok());
    let expired = authorization.valid_until(Instant::now());
    let (id, _, _) = bridge
        .enqueue_edit("designer-test", &request, expired, Some(true), || Ok(()))
        .unwrap();
    assert!(gateway.take_designer_edit(id).is_err());
}
