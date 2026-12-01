use super::*;
use crate::gateways::GatewayManager;

const OWNER: &str = "designer-open-test";

fn fixture() -> (GatewayManager, McpAuthorization) {
    let gateway = GatewayManager::mcp_test_manager();
    gateway.mcp_authorize_client(OWNER, true);
    let authorization = gateway.mcp_approval_authorization(OWNER).unwrap();
    (gateway, authorization)
}

fn request() -> Value {
    json!({"kind":"panel","source":{"kind":"saved","id":"p-1"},
        "expectedWorkspaceRevision":0,"expectedLibraryRevision":0})
}

fn report(editor: Uuid, kind: Kind) -> Snapshot {
    Snapshot {
        editor_id: editor,
        editor_revision: 0,
        kind,
        dirty: false,
        can_undo: false,
        can_redo: false,
        busy: false,
        draft: None,
    }
}

#[test]
fn prepared_open_requires_exact_confirmation_and_establishes_a_fresh_owned_session() {
    let (gateway, authorization) = fixture();
    let bridge = &gateway.designer_editor;
    let old = Uuid::new_v4();
    let new = Uuid::new_v4();
    let old_session = bridge
        .lock()
        .attach(OWNER, old, None, Instant::now())
        .unwrap();
    let mut args = request();
    args["expectedEditor"] = json!({"editorId":old,"editorRevision":7});
    let (id, reply) = bridge
        .enqueue_open(OWNER, &args, authorization.clone(), || Ok(()))
        .unwrap();
    assert!(bridge
        .enqueue_open(OWNER, &args, authorization, || Ok(()))
        .is_err());
    assert!(!gateway.confirm_designer_open(id, &[old]).unwrap());
    assert!(gateway
        .take_designer_open(Uuid::new_v4())
        .unwrap()
        .is_none());
    let task = gateway.take_designer_open(id).unwrap().unwrap();
    assert!(task.expects(old));
    assert_eq!(task.expected_editor.unwrap().editor_revision, 7);
    assert!(gateway.take_designer_open(id).unwrap().is_none());
    assert!(!gateway
        .finish_designer_open(id, Some(report(new, Kind::Panel)), None)
        .unwrap());
    assert!(!gateway.confirm_designer_open(id, &[]).unwrap());
    assert!(gateway.confirm_designer_open(id, &[old]).unwrap());
    assert!(!gateway.confirm_designer_open(id, &[old]).unwrap());
    assert!(!gateway
        .finish_designer_open(id, Some(report(old, Kind::Panel)), None)
        .unwrap());
    assert!(!gateway
        .finish_designer_open(id, Some(report(new, Kind::Widget)), None)
        .unwrap());
    assert!(gateway
        .finish_designer_open(id, Some(report(new, Kind::Panel)), None)
        .unwrap());
    assert!(!gateway
        .finish_designer_open(id, Some(report(new, Kind::Panel)), None)
        .unwrap());
    let result = reply.try_recv().unwrap().unwrap();
    let session = canonical_id(&result, "sessionId").unwrap();
    assert_ne!(session, old_session);
    assert_eq!(result["revision"], 0);
    assert_eq!(result["libraryRevision"], 0);
    assert!(bridge
        .lock()
        .owned(OWNER, old_session, Instant::now())
        .is_err());
    assert_eq!(
        bridge
            .lock()
            .owned(OWNER, session, Instant::now())
            .unwrap()
            .editor_id,
        new
    );
    assert!(bridge
        .lock()
        .owned("other", session, Instant::now())
        .is_err());
}

#[test]
fn foreign_visible_and_hidden_editors_are_protected_and_rejected_preparation_is_reusable() {
    let (gateway, authorization) = fixture();
    let bridge = &gateway.designer_editor;
    let hidden = Uuid::new_v4();
    let lease = bridge
        .lock()
        .attach("another owner", hidden, None, Instant::now())
        .unwrap();
    let mut visible_request = request();
    visible_request["expectedEditor"] = json!({"editorId":hidden,"editorRevision":0});
    assert!(bridge
        .enqueue_open(OWNER, &visible_request, authorization.clone(), || Ok(()))
        .is_err());
    let args = request();
    let (id, response) = bridge
        .enqueue_open(OWNER, &args, authorization.clone(), || Ok(()))
        .unwrap();
    assert!(gateway.take_designer_open(id).unwrap().is_some());
    assert!(!gateway
        .confirm_designer_open(id, &[Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()])
        .unwrap());
    assert!(gateway
        .confirm_designer_open(id, &[hidden])
        .unwrap_err()
        .contains("different MCP client"));
    assert!(gateway
        .finish_designer_open(id, None, Some("Editor unavailable".into()))
        .unwrap());
    assert_eq!(
        response.try_recv().unwrap().unwrap_err(),
        "Editor unavailable"
    );
    assert!(bridge
        .lock()
        .owned("another owner", lease, Instant::now())
        .is_ok());
    let result = bridge
        .exchange_open(
            OWNER,
            &args,
            authorization,
            || Ok(()),
            |id| {
                assert!(gateway.take_designer_open(id).unwrap().is_some());
                assert!(gateway.confirm_designer_open(id, &[]).unwrap());
                gateway
                    .finish_designer_open(id, Some(report(Uuid::new_v4(), Kind::Panel)), None)
                    .unwrap()
            },
        )
        .unwrap();
    assert!(result["sessionId"].is_string());
}

#[test]
fn expired_revoked_and_reloaded_preparation_cannot_acquire_mutation_authority() {
    let (gateway, authorization) = fixture();
    let bridge = &gateway.designer_editor;
    let args = request();
    let enqueue = || {
        bridge
            .enqueue_open(OWNER, &args, authorization.clone(), || Ok(()))
            .unwrap()
    };
    let (id, response) = enqueue();
    assert!(gateway.take_designer_open(id).unwrap().is_some());
    bridge.lock().open.as_mut().unwrap().deadline = Instant::now();
    assert!(!gateway.confirm_designer_open(id, &[]).unwrap());
    bridge.page_started("main");
    assert!(response.try_recv().is_err());
    let (id, response) = enqueue();
    assert!(gateway.take_designer_open(id).unwrap().is_some());
    gateway.mcp_authorize_client(OWNER, false);
    assert!(!matches!(gateway.confirm_designer_open(id, &[]), Ok(true)));
    assert!(response.try_recv().is_err());
    assert!(bridge.lock().lease.is_none());
}

#[test]
fn invalid_input_and_failed_delivery_leave_the_request_slot_empty() {
    let (gateway, authorization) = fixture();
    let bridge = &gateway.designer_editor;
    let args = request();
    assert!(bridge
        .open_request(OWNER, &args, authorization.clone(), || Ok(()))
        .is_err());
    let mut invalid = args.clone();
    invalid["source"]["id"] = json!("invalid/path");
    assert!(OpenTask::decode(&invalid).is_err());
    invalid["source"] = json!({"kind":"blank","id":"unexpected"});
    assert!(OpenTask::decode(&invalid).is_err());
    assert!(bridge
        .exchange_open(OWNER, &args, authorization, || Ok(()), |_| false)
        .is_err());
    assert!(bridge.lock().open.is_none());
}

#[test]
fn a_workspace_commit_after_preparation_fences_the_open() {
    let (gateway, authorization) = fixture();
    let bridge = &gateway.designer_editor;
    let args = request();
    let (id, reply) = bridge
        .enqueue_open(OWNER, &args, authorization, || Ok(()))
        .unwrap();
    assert!(gateway.take_designer_open(id).unwrap().is_some());
    let current = gateway
        .request(json!({"command":"designer_workspace_read","clientId":"designer-sqlite-window"}));
    assert_eq!(current["ok"], true, "{current}");
    let value = current["state"]["designerWorkspace"]["value"].clone();
    let saved = gateway.request(
        json!({"command":"designer_workspace_write","clientId":"designer-sqlite-window",
        "expectedRevision":0,"expectedLibraryRevision":0,"value":value}),
    );
    assert_eq!(saved["ok"], true, "{saved}");
    let error = gateway.confirm_designer_open(id, &[]).unwrap_err();
    assert!(error.contains("workspace changed"), "{error}");
    assert!(gateway.finish_designer_open(id, None, Some(error)).unwrap());
    assert!(reply.try_recv().unwrap().is_err());
    assert!(bridge.lock().lease.is_none());
}
