use super::*;
use crate::gateways::GatewayManager;

const OWNER: &str = "profile-editor-mutation-test";

fn fixture() -> (GatewayManager, McpAuthorization, Uuid, Uuid, Value) {
    let gateway = GatewayManager::mcp_test_manager();
    gateway.mcp_authorize_client(OWNER, true);
    let authorization = gateway.mcp_approval_authorization(OWNER).unwrap();
    let editor = Uuid::new_v4();
    let session = Lease::attach(
        &mut gateway.profile_editor.lock().lease,
        OWNER,
        editor,
        None,
        Instant::now(),
    )
    .unwrap();
    let document = json!(osg_profiles::new_document("Mounted").unwrap());
    let args = json!({"sessionId":session, "expectedEditorRevision":7, "edits":[{"kind":"set_name","name":"Edited"}]});
    (
        gateway,
        authorization,
        editor,
        canonical_id(&document, "id").unwrap(),
        args,
    )
}

fn snapshot(editor: Uuid, profile: Uuid, revision: u64, draft: bool) -> Snapshot {
    let mut document = osg_profiles::new_document("Mounted").unwrap();
    document.id = profile.to_string();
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
        draft: draft.then(|| Draft {
            document: json!(document),
            assignments: vec![],
        }),
    }
}

#[test]
fn profile_editor_mutation_requires_exact_claim_and_acknowledgement() {
    let (gateway, authorization, editor, profile, args) = fixture();
    let bridge = &gateway.profile_editor;
    let sample = |id, include| {
        assert_eq!(id, editor);
        Ok((0, snapshot(editor, profile, 7, include)))
    };
    let receipt = bridge
        .mutate_with(
            Mutation::Change,
            &args,
            authorization.clone(),
            || Ok(()),
            sample,
            |id| {
                assert!(!bridge.finish_mutation(
                    id,
                    Some(snapshot(editor, profile, 8, false)),
                    None
                ));
                let ticket = gateway.take_profile_editor_mutation(id).unwrap().unwrap();
                let Action::Replace {
                    document,
                    assignments,
                } = ticket.action
                else {
                    panic!("replacement")
                };
                assert_eq!(document["name"], "Edited");
                assert!(assignments.is_empty());
                assert!(gateway.take_profile_editor_mutation(id).unwrap().is_none());
                assert!(bridge
                    .request_with(
                        "profile_editor_release",
                        OWNER,
                        &args,
                        || Ok(()),
                        |_, _| panic!("release does not sample")
                    )
                    .is_err());
                assert!(!bridge.finish_mutation(
                    id,
                    Some(snapshot(Uuid::new_v4(), profile, 8, false)),
                    None
                ));
                assert!(!bridge.finish_mutation(
                    id,
                    Some(snapshot(editor, profile, 8, true)),
                    None
                ));
                assert!(bridge.finish_mutation(
                    id,
                    Some(snapshot(editor, profile, 8, false)),
                    None
                ));
                assert!(!bridge.finish_mutation(id, None, Some("late".into())));
                true
            },
        )
        .unwrap();
    assert_eq!(receipt["editorRevision"], 8);
    assert_eq!(receipt["sessionId"], args["sessionId"]);
    assert_eq!(receipt["effects"], json!({"saved":false,"applied":false}));
    assert_eq!(receipt["diff"]["changes"][0]["path"], "/document/name");
    let undo = json!({"sessionId":args["sessionId"],"expectedEditorRevision":7,"action":"undo"});
    let result = bridge
        .mutate_with(
            Mutation::History,
            &undo,
            authorization,
            || Ok(()),
            sample,
            |id| {
                assert!(matches!(
                    gateway
                        .take_profile_editor_mutation(id)
                        .unwrap()
                        .unwrap()
                        .action,
                    Action::Undo
                ));
                let mut updated = snapshot(editor, profile, 8, false);
                updated.can_redo = true;
                assert!(bridge.finish_mutation(id, Some(updated), None));
                true
            },
        )
        .unwrap();
    assert_eq!(result["canRedo"], true);
    assert!(result.get("diff").is_none());
}

#[test]
fn profile_editor_save_commits_only_the_captured_draft_with_a_native_receipt() {
    let (gateway, authorization, editor, profile, mut args) = fixture();
    args["editorId"] = json!(editor);
    args["expectedSavedRevision"] = Value::Null;
    args["expectedActiveOwner"] = Value::Null;
    args["apply"] = json!("save-only");
    let bridge = &gateway.profile_editor;
    let result = bridge
        .mutate_with(
            Mutation::Save,
            &args,
            authorization,
            || Ok(()),
            |_, include| {
                assert!(include);
                Ok((0, snapshot(editor, profile, 7, true)))
            },
            |id| {
                assert!(gateway.commit_profile_editor_save(id).is_err());
                assert!(matches!(
                    gateway
                        .take_profile_editor_mutation(id)
                        .unwrap()
                        .unwrap()
                        .action,
                    Action::Save
                ));
                let mut updated = snapshot(editor, profile, 8, false);
                updated.base_revision = Some(1);
                updated.dirty = false;
                assert!(!bridge.finish_mutation(id, Some(updated), None));
                let saved = gateway.commit_profile_editor_save(id).unwrap();
                assert_eq!(saved["document"]["id"], json!(profile));
                assert_eq!(saved["document"]["name"], "Mounted");
                assert_eq!(saved["assignments"], json!([]));
                assert!(gateway.commit_profile_editor_save(id).is_err());
                let mut updated = snapshot(editor, profile, 8, false);
                updated.base_revision = Some(1);
                updated.dirty = false;
                assert!(bridge.finish_mutation(id, Some(updated), None));
                true
            },
        )
        .unwrap();
    assert_eq!(result["baseRevision"], 1);
    assert_eq!(result["sessionId"], args["sessionId"]);
    assert_eq!(result["effects"], json!({"saved":true,"applied":false}));
    assert_eq!(result["saveApplication"]["state"], "saved");
}

#[test]
fn profile_editor_discard_claims_the_exact_draft_and_retires_its_session() {
    for dirty in [false, true] {
        let (gateway, authorization, editor, profile, args) = fixture();
        let bridge = &gateway.profile_editor;
        let sample = |_: Uuid, include: bool| {
            assert!(!include);
            let mut observed = snapshot(editor, profile, 7, false);
            observed.dirty = dirty;
            Ok((0, observed))
        };
        if dirty {
            assert!(bridge
                .mutate_with(
                    Mutation::Discard { allow_dirty: false },
                    &args,
                    authorization.clone(),
                    || Ok(()),
                    sample,
                    |_| panic!("dirty needs approval")
                )
                .is_err());
        }
        let result = bridge.mutate_with(
            Mutation::Discard { allow_dirty: dirty }, &args, authorization.clone(), || Ok(()), sample,
            |id| {
                assert!(!bridge.finish_mutation(id, None, None));
                let ticket = gateway.take_profile_editor_mutation(id).unwrap().unwrap();
                assert!(matches!(ticket.action, Action::Discard { allow_dirty } if allow_dirty == dirty));
                assert!(!bridge.finish_mutation(id, Some(snapshot(editor, profile, 7, false)), None));
                assert!(bridge.finish_mutation(id, None, None));
                assert!(!bridge.finish_mutation(id, None, None));
                true
            }
        ).unwrap();
        assert_eq!(result["discarded"], true);
        assert_eq!(result["editorId"], json!(editor));
        assert_eq!(result["effects"], json!({"saved":false,"applied":false}));
        assert!(bridge
            .mutate_with(
                Mutation::Discard { allow_dirty: false },
                &args,
                authorization,
                || Ok(()),
                |_, _| panic!("the lease was retired"),
                |_| false
            )
            .is_err());
    }
}

#[test]
fn profile_editor_mutation_fences_stale_busy_unavailable_and_revoked_requests() {
    let (gateway, authorization, editor, profile, args) = fixture();
    let bridge = &gateway.profile_editor;
    assert!(bridge
        .mutate_with(
            Mutation::Change,
            &args,
            authorization.clone(),
            || Ok(()),
            |_, include| Ok((0, snapshot(editor, profile, 8, include))),
            |_| panic!("stale")
        )
        .is_err());
    assert!(bridge
        .mutate_with(
            Mutation::Change,
            &args,
            authorization.clone(),
            || Ok(()),
            |_, include| {
                let mut snapshot = snapshot(editor, profile, 7, include);
                snapshot.busy = true;
                Ok((0, snapshot))
            },
            |_| panic!("busy")
        )
        .is_err());
    let redo = json!({"sessionId":args["sessionId"],"expectedEditorRevision":7,"action":"redo"});
    let sample = |_, include| Ok((0, snapshot(editor, profile, 7, include)));
    assert!(bridge
        .mutate_with(
            Mutation::History,
            &redo,
            authorization.clone(),
            || Ok(()),
            sample,
            |_| panic!("unavailable")
        )
        .is_err());
    assert!(bridge
        .mutate_with(
            Mutation::Change,
            &args,
            authorization.clone(),
            || Err::<(), _>("revoked".into()),
            sample,
            |_| panic!("unauthorized")
        )
        .is_err());
    assert!(bridge
        .mutate_with(
            Mutation::Change,
            &args,
            authorization,
            || Ok(()),
            sample,
            |id| {
                gateway.mcp_authorize_client(OWNER, false);
                assert!(gateway.take_profile_editor_mutation(id).unwrap().is_none());
                false
            }
        )
        .is_err());
    assert!(bridge.lock().mutation.is_none());
}

#[test]
fn profile_editor_mutation_reports_renderer_failure_and_release_cancels_unclaimed_work() {
    let (gateway, authorization, editor, profile, args) = fixture();
    let bridge = &gateway.profile_editor;
    let redo = json!({"sessionId":args["sessionId"],"expectedEditorRevision":7,"action":"redo"});
    let sample = |_, include| {
        let mut current = snapshot(editor, profile, 7, include);
        current.can_redo = true;
        Ok((0, current))
    };
    let error = bridge
        .mutate_with(
            Mutation::History,
            &redo,
            authorization.clone(),
            || Ok(()),
            sample,
            |id| {
                assert!(matches!(
                    gateway
                        .take_profile_editor_mutation(id)
                        .unwrap()
                        .unwrap()
                        .action,
                    Action::Redo
                ));
                assert!(bridge.finish_mutation(
                    id,
                    None,
                    Some("renderer rejected the edit".into())
                ));
                true
            },
        )
        .unwrap_err();
    assert_eq!(error, "renderer rejected the edit");
    let error = bridge
        .mutate_with(
            Mutation::History,
            &redo,
            authorization,
            || Ok(()),
            sample,
            |id| {
                let released = bridge
                    .request_with(
                        "profile_editor_release",
                        OWNER,
                        &redo,
                        || Ok(()),
                        |_, _| panic!("release does not sample"),
                    )
                    .unwrap();
                assert_eq!(released["released"], true);
                assert!(gateway.take_profile_editor_mutation(id).unwrap().is_none());
                true
            },
        )
        .unwrap_err();
    assert!(error.contains("not confirmed"));
}
