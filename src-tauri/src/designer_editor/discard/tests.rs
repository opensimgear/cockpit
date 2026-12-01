use super::*;
use crate::gateways::GatewayManager;

#[test]
fn preview_reports_dirty_only_for_an_exact_owned_idle_editor() {
    let bridge = EditorBridge::default();
    let editor = Uuid::new_v4();
    let owner = "discard-owner";
    let session = bridge
        .lock()
        .attach(owner, editor, None, Instant::now())
        .unwrap();
    let inspect = |owner, revision, actual, dirty, busy, kind| {
        bridge.discard_preview_with(
            owner,
            session,
            revision,
            || Ok(()),
            |requested| {
                assert_eq!(requested, editor);
                Ok((
                    0,
                    Snapshot {
                        editor_id: editor,
                        editor_revision: actual,
                        busy,
                        dirty,
                        kind,
                        can_undo: false,
                        can_redo: false,
                        draft: None,
                    },
                ))
            },
        )
    };
    assert_eq!(
        inspect(owner, 5, 5, true, false, Kind::Panel).unwrap(),
        Some("Panel draft")
    );
    assert_eq!(
        inspect(owner, 5, 5, true, false, Kind::Widget).unwrap(),
        Some("Widget draft")
    );
    assert_eq!(
        inspect(owner, 5, 5, false, false, Kind::Widget).unwrap(),
        None
    );
    assert!(inspect("other owner", 5, 5, true, false, Kind::Widget).is_err());
    assert!(inspect(owner, 4, 5, true, false, Kind::Widget)
        .unwrap_err()
        .contains("revision changed"));
    assert!(inspect(owner, 5, 5, true, true, Kind::Widget)
        .unwrap_err()
        .contains("busy"));
    bridge.page_started("main");
    assert!(inspect(owner, 5, 5, false, false, Kind::Widget).is_err());
}

#[test]
fn discard_requires_the_running_main_window() {
    let gateway = GatewayManager::mcp_test_manager();
    let owner = "detached-designer";
    gateway.mcp_authorize_client(owner, true);
    let authorization = gateway.mcp_approval_authorization(owner).unwrap();
    let bridge = &gateway.designer_editor;
    let session = bridge
        .lock()
        .attach(owner, Uuid::new_v4(), None, Instant::now())
        .unwrap();
    assert!(bridge
        .discard_preview(owner, &session.to_string(), 0, || Ok(()))
        .is_err());
    let request = json!({"sessionId":session,"expectedEditorRevision":0});
    assert!(bridge
        .discard_request(owner, &request, authorization, false, || Ok(()))
        .is_err());
}
