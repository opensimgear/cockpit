use super::*;
use crate::gateways::GatewayManager;

const OWNER: &str = "profile-editor-open-test";

fn fixture() -> (GatewayManager, McpAuthorization) {
    let gateway = GatewayManager::mcp_test_manager();
    gateway.mcp_authorize_client(OWNER, true);
    let authorization = gateway.mcp_approval_authorization(OWNER).unwrap();
    (gateway, authorization)
}

fn blank() -> Value {
    json!({"binding":"visible-editor","source":{"kind":"blank","name":" Local draft "},"expectedEditor":null})
}

fn saved(kind: &str, revision: u64) -> Value {
    json!({"binding":"visible-editor","source":{"kind":kind,
        "profileId":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":revision},"expectedEditor":null})
}

fn snapshot(editor: Uuid, profile: Uuid, base_revision: Option<u64>) -> Snapshot {
    Snapshot {
        editor_id: editor,
        editor_revision: 1,
        profile_id: profile,
        base_revision,
        dirty: base_revision.is_none(),
        busy: false,
        read_only: false,
        conflict: false,
        can_undo: false,
        can_redo: false,
        draft: None,
    }
}

#[test]
fn profile_editor_open_blank_transitions_once_and_establishes_a_private_session() {
    let (gateway, authorization) = fixture();
    let editor = Uuid::new_v4();
    let profile = Uuid::new_v4();
    let bridge = &gateway.profile_editor;
    let data = bridge
        .open_with(
            &blank(),
            authorization,
            || Ok(()),
            |id| {
                assert!(gateway.confirm_profile_editor_open(id, None, &[]).is_err());
                assert!(gateway
                    .take_profile_editor_open(Uuid::new_v4())
                    .unwrap()
                    .is_none());
                let task = gateway.take_profile_editor_open(id).unwrap().unwrap();
                assert!(matches!(task.source,Source::Blank {name} if name == "Local draft"));
                assert!(gateway.take_profile_editor_open(id).unwrap().is_none());
                assert!(gateway
                    .confirm_profile_editor_open(id, None, &[editor, profile])
                    .is_err());
                let prepared = gateway.confirm_profile_editor_open(id, None, &[]).unwrap();
                assert!(prepared["profiles"].is_array());
                assert!(prepared.get("document").is_none());
                assert!(gateway.confirm_profile_editor_open(id, None, &[]).is_err());
                assert!(!gateway
                    .finish_profile_editor_open(id, Some(snapshot(editor, profile, Some(1))), None)
                    .unwrap());
                assert!(gateway
                    .finish_profile_editor_open(id, Some(snapshot(editor, profile, None)), None)
                    .unwrap());
                assert!(!gateway
                    .finish_profile_editor_open(id, Some(snapshot(editor, profile, None)), None)
                    .unwrap());
                true
            },
        )
        .unwrap();
    assert_eq!(data["editorId"], json!(editor));
    assert_eq!(data["effects"], json!({"saved":false,"applied":false}));
    let session = canonical_id(&data, "sessionId").unwrap();
    assert!(Lease::owned(&mut bridge.lock().lease, OWNER, session, Instant::now()).is_ok());
}

#[test]
fn profile_editor_open_validates_the_saved_source_and_copy_identity_at_confirmation() {
    let (gateway, authorization) = fixture();
    let bridge = &gateway.profile_editor;
    let profile = Uuid::parse_str(osg_profiles::DEFAULT_PROFILE_ID).unwrap();
    let error = bridge
        .open_with(
            &saved("saved", 2),
            authorization.clone(),
            || Ok(()),
            |id| {
                assert!(gateway.take_profile_editor_open(id).unwrap().is_some());
                let error = gateway
                    .confirm_profile_editor_open(id, None, &[])
                    .unwrap_err();
                assert!(gateway
                    .finish_profile_editor_open(id, None, Some(error))
                    .unwrap());
                true
            },
        )
        .unwrap_err();
    assert!(error.contains("source profile revision changed"));
    let editor = Uuid::new_v4();
    let opened = bridge
        .open_with(
            &saved("saved", 1),
            authorization.clone(),
            || Ok(()),
            |id| {
                assert!(gateway.take_profile_editor_open(id).unwrap().is_some());
                let prepared = gateway.confirm_profile_editor_open(id, None, &[]).unwrap();
                assert_eq!(prepared["document"]["id"], json!(profile));
                assert!(prepared["assignments"].is_array());
                assert!(!gateway
                    .finish_profile_editor_open(
                        id,
                        Some(snapshot(editor, Uuid::new_v4(), Some(1))),
                        None
                    )
                    .unwrap());
                assert!(gateway
                    .finish_profile_editor_open(id, Some(snapshot(editor, profile, Some(1))), None)
                    .unwrap());
                true
            },
        )
        .unwrap();
    let mut args = saved("copy", 1);
    args["expectedEditor"] = json!({"editorId":editor,"editorRevision":1});
    let copied = bridge
        .open_with(
            &args,
            authorization,
            || Ok(()),
            |id| {
                assert!(gateway.take_profile_editor_open(id).unwrap().is_some());
                assert!(gateway
                    .confirm_profile_editor_open(id, None, &[editor])
                    .is_err());
                let expected = || {
                    Some(ExpectedEditor {
                        editor_id: editor,
                        editor_revision: 1,
                    })
                };
                assert!(gateway
                    .confirm_profile_editor_open(id, expected(), &[])
                    .is_err());
                assert!(gateway
                    .confirm_profile_editor_open(id, expected(), &[editor])
                    .is_ok());
                assert!(!gateway
                    .finish_profile_editor_open(
                        id,
                        Some(snapshot(editor, Uuid::new_v4(), None)),
                        None
                    )
                    .unwrap());
                assert!(!gateway
                    .finish_profile_editor_open(
                        id,
                        Some(snapshot(Uuid::new_v4(), profile, None)),
                        None
                    )
                    .unwrap());
                assert!(gateway
                    .finish_profile_editor_open(
                        id,
                        Some(snapshot(Uuid::new_v4(), Uuid::new_v4(), None)),
                        None
                    )
                    .unwrap());
                true
            },
        )
        .unwrap();
    assert_ne!(copied["sessionId"], opened["sessionId"]);
    assert!(copied["baseRevision"].is_null());
}

#[test]
fn profile_editor_open_protects_foreign_hidden_editors_and_revoked_requests() {
    let (gateway, authorization) = fixture();
    let bridge = &gateway.profile_editor;
    let foreign = Uuid::new_v4();
    Lease::attach(
        &mut bridge.lock().lease,
        "foreign-owner",
        foreign,
        None,
        Instant::now(),
    )
    .unwrap();
    let error = bridge
        .open_with(
            &blank(),
            authorization.clone(),
            || Ok(()),
            |id| {
                assert!(gateway.take_profile_editor_open(id).unwrap().is_some());
                let error = gateway
                    .confirm_profile_editor_open(id, None, &[foreign])
                    .unwrap_err();
                assert!(gateway
                    .finish_profile_editor_open(id, None, Some(error))
                    .unwrap());
                true
            },
        )
        .unwrap_err();
    assert!(error.contains("different MCP client"));
    assert!(bridge
        .open_with(
            &blank(),
            authorization.clone(),
            || Ok(()),
            |id| {
                gateway.mcp_authorize_client(OWNER, false);
                assert!(gateway.take_profile_editor_open(id).unwrap().is_none());
                true
            }
        )
        .is_err());
    assert!(bridge.lock().opening.is_none());
    assert!(bridge
        .open_with(
            &blank(),
            authorization.clone(),
            || Err::<(), _>("revoked".into()),
            |_| panic!("unauthorized")
        )
        .is_err());
    let mut invalid = blank();
    invalid["source"]["name"] = json!("\n ");
    assert!(bridge
        .open_with(
            &invalid,
            authorization,
            || Ok(()),
            |_| panic!("invalid name")
        )
        .is_err());
}
