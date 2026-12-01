use super::*;
use crate::gateways::GatewayManager;

const OWNER: &str = "designer-save-test";
const TOKEN: &str = "host-9";

fn fixture() -> (GatewayManager, McpAuthorization, Uuid, Value) {
    let gateway = GatewayManager::mcp_test_manager();
    gateway.mcp_authorize_client(OWNER, true);
    let authorization = gateway.mcp_approval_authorization(OWNER).unwrap();
    let editor = Uuid::new_v4();
    let session = gateway
        .designer_editor
        .lock()
        .attach(OWNER, editor, None, Instant::now())
        .unwrap();
    let request = json!({"sessionId":session,"expectedEditorRevision":7,
        "expectedWorkspaceRevision":3,"expectedLibraryRevision":4});
    (gateway, authorization, editor, request)
}

fn report(editor: Uuid, kind: Kind, draft: bool) -> Snapshot {
    Snapshot {
        editor_id: editor,
        editor_revision: 7,
        kind,
        dirty: true,
        busy: false,
        can_undo: true,
        can_redo: false,
        draft: draft.then_some(json!({"id":"source","title":"Mounted"})),
    }
}

fn build(kind: Kind) -> Value {
    let mut value = json!({"artifactHash":format!("sha256:{}","a".repeat(64)),
        "target":{"kind":"browser","motion":false,"audio":true}});
    if kind == Kind::Widget {
        value["target"]["width"] = json!(16);
        value["target"]["height"] = json!(24);
    } else {
        value["expectedHostToken"] = json!(TOKEN);
    }
    value
}

#[test]
fn prepare_save_claims_once_and_only_returns_the_matching_build() {
    let (gateway, authorization, editor, request) = fixture();
    let bridge = &gateway.designer_editor;
    let result = bridge
        .save_request_with(
            "designer_editor_prepare_save",
            &request,
            authorization.clone(),
            || Ok(()),
            |sampled, draft| {
                assert_eq!(sampled, editor);
                assert!(!draft);
                Ok((0, report(editor, Kind::Widget, draft)))
            },
            |id| {
                assert!(bridge.take_save(Uuid::new_v4()).is_none());
                assert!(gateway.take_designer_save(id).unwrap().is_some());
                assert!(gateway.take_designer_save(id).unwrap().is_none());
                assert!(gateway
                    .commit_designer_save_workspace(id, json!({}))
                    .unwrap_err()
                    .contains("cannot write"));
                let mut result = build(Kind::Widget);
                result["editorId"] = json!(editor);
                result["editorRevision"] = json!(7);
                result["kind"] = json!("widget");
                assert!(bridge.finish_save(id, Some(result), None));
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(result["expectedBuild"], build(Kind::Widget));
    assert_eq!(result["revision"], 3);
    assert!(bridge.lock().save.is_none());
    let error = bridge
        .save_request_with(
            "designer_editor_prepare_save",
            &request,
            authorization,
            || Ok(()),
            |_, draft| Ok((0, report(editor, Kind::Widget, draft))),
            |id| {
                assert!(bridge.take_save(id).is_some());
                assert!(bridge.finish_save(id, Some(json!({"editorId":Uuid::new_v4()})), None));
                Ok(())
            },
        )
        .unwrap_err();
    assert!(error.contains("changed"));
}

#[test]
fn widget_save_verifies_the_snapshot_and_keeps_commit_when_delivery_fails() {
    let (gateway, authorization, editor, mut request) = fixture();
    let bridge = &gateway.designer_editor;
    request["expectedBuild"] = build(Kind::Widget);
    let receipt = bridge
        .save_request_with(
            "designer_editor_save",
            &request,
            authorization,
            || Ok(()),
            |_, draft| Ok((0, report(editor, Kind::Widget, draft))),
            |id| {
                let workspace = json!({"sources":[{"id":"source","title":"Mounted"}]});
                assert!(bridge
                    .commit_save(id, workspace.clone(), |_| panic!("unclaimed"))
                    .is_err());
                assert!(bridge.take_save(id).is_some());
                assert!(bridge
                    .commit_save(
                        id,
                        json!({"sources":[{"id":"source","title":"Changed"}]}),
                        |_| panic!("stale")
                    )
                    .is_err());
                assert!(bridge
                    .commit_save(id, workspace.clone(), |_| Err("revision conflict".into()))
                    .is_err());
                bridge
                    .commit_save(id, workspace.clone(), |write| {
                        assert_eq!(write["value"], workspace);
                        assert_eq!(write["expectedRevision"], 3);
                        assert_eq!(write["expectedLibraryRevision"], 4);
                        Ok(json!({"revision":4,"libraryRevision":5,"value":workspace}))
                    })
                    .unwrap();
                assert!(bridge
                    .commit_save(id, workspace, |_| panic!("committed"))
                    .is_err());
                assert!(bridge.lock().lease.is_none());
                bridge.page_started("main");
                assert!(bridge.save_authorization(id).is_none());
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(receipt["revision"], 4);
    assert_eq!(receipt["libraryRevision"], 5);
    assert_eq!(
        receipt["artifactHash"],
        request["expectedBuild"]["artifactHash"]
    );
    assert!(receipt.get("selection").is_none());
}

#[test]
fn panel_save_observes_post_commit_selection_failure_and_keeps_the_lease() {
    let (gateway, authorization, editor, mut request) = fixture();
    let bridge = &gateway.designer_editor;
    request["expectedBuild"] = build(Kind::Panel);
    let hash = &request["expectedBuild"]["artifactHash"];
    let receipt = bridge.save_request_with("designer_editor_save", &request, authorization, || Ok(()),
        |_, draft| Ok((0, report(editor, Kind::Panel, draft))),
        |id| {
            let empty = json!({"drafts":[{"id":"source","title":"Mounted"}]});
            assert!(bridge.take_save(id).is_some());
            assert!(bridge.admit_save_companion(id,"companion_status",&json!({})).is_err());
            assert!(bridge.commit_save(id, empty.clone(), |_| panic!("missing build")).is_err());
            let mut workspace = empty;
            workspace["publications"] = json!({"source":[{"publicationHash":hash,"document":{},"assets":[]}]});
            bridge.commit_save(id, workspace, |_| Ok(json!({"revision":4,"libraryRevision":5}))).unwrap();
            assert!(bridge.admit_save_companion(id,"companion_status",&json!({})).is_ok());
            assert!(bridge.admit_save_companion(id,"companion_status",&json!({})).is_err());
            assert!(bridge.record_save_companion(id,"companion_status",&json!({}),
                &json!({"ok":true,"state":{"companions":{"host":{"snapshotToken":"new-token"}}}})).is_err());
            assert!(bridge.finish_save(id, Some(json!({"editorId":editor,
                "selection":{"state":"uncertain","message":"Companion assignments changed."}})), None));
            assert!(bridge.lock().lease.is_some());
            Ok(())
        }).unwrap();
    assert_eq!(receipt["revision"], 4);
    assert_eq!(receipt["selection"]["state"], "failed");
    assert_eq!(
        receipt["selection"]["message"],
        "Companion assignments changed."
    );
}

#[test]
fn revoke_and_navigation_block_uncommitted_save_admission() {
    let (gateway, authorization, editor, mut request) = fixture();
    let bridge = &gateway.designer_editor;
    request["expectedBuild"] = build(Kind::Widget);
    let result = bridge.save_request_with(
        "designer_editor_save",
        &request,
        authorization.clone(),
        || Ok(()),
        |_, draft| Ok((1, report(editor, Kind::Widget, draft))),
        |_| panic!("page changed"),
    );
    assert!(result.unwrap_err().contains("changed"));
    let result = bridge.save_request_with(
        "designer_editor_save",
        &request,
        authorization,
        || Ok(()),
        |_, draft| Ok((0, report(editor, Kind::Widget, draft))),
        |id| {
            assert!(bridge.take_save(id).is_some());
            gateway.mcp_authorize_client(OWNER, false);
            assert!(gateway
                .commit_designer_save_workspace(id, json!({}))
                .is_err());
            assert!(!bridge.finish_save(id, None, None));
            Err("revoked".into())
        },
    );
    assert_eq!(result.unwrap_err(), "revoked");
}
