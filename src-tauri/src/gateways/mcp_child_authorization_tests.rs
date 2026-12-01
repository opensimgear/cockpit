use super::*;

fn child() -> String {
    crate::mcp_tools::native_client(&format!(
        "{}{}",
        crate::mcp_tools::ASSISTANT_RUN_PREFIX,
        uuid::Uuid::new_v4()
    ))
}

#[test]
fn assistant_child_requires_a_fresh_identity_and_an_enabled_root_parent() {
    let manager = GatewayManager::mcp_test_manager();
    let parent = crate::mcp_tools::native_client("child-authority-parent");
    let first = child();
    assert!(manager
        .mcp_authorize_assistant_child(&first, &parent)
        .is_err());
    manager.mcp_authorize_client(&parent, true);
    assert!(manager
        .mcp_authorize_assistant_child(&parent, &parent)
        .is_err());
    manager
        .mcp_authorize_assistant_child(&first, &parent)
        .unwrap();
    assert!(manager
        .mcp_authorize_assistant_child(&first, &parent)
        .is_err());
    assert!(manager
        .mcp_authorize_assistant_child(&child(), &first)
        .is_err());
    assert!(manager.mcp_approval_authorization(&first).is_ok());
    manager.mcp_authorize_client(&parent, false);
    assert!(manager
        .mcp_authorize_assistant_child(&child(), &parent)
        .is_err());
    assert!(manager.mcp_approval_authorization(&first).is_err());
    manager.shutdown();
}

#[test]
fn parent_revocation_fences_child_commit_and_reenable_never_revives_old_authority() {
    let manager = GatewayManager::mcp_test_manager();
    let parent = crate::mcp_tools::native_client("parent-revocation");
    let first = child();
    manager.mcp_authorize_client(&parent, true);
    manager
        .mcp_authorize_assistant_child(&first, &parent)
        .unwrap();
    let authority = manager.mcp_approval_authorization(&first).unwrap();
    let created = manager.request(json!({
        "command":"profile_create","name":"Child approval target","clientId":"child-test-desktop"
    }));
    assert_eq!(created["ok"], true, "{created}");
    let document = &created["state"]["profiles"]["document"];
    let request = json!({
        "command":"profile_delete", "clientId":first,
        "id":document["id"], "expectedRevision":document["revision"]
    });

    manager.mcp_authorize_client(&parent, false);
    assert!(manager.check_mcp_authorization(Some(&authority)).is_err());
    manager.mcp_authorize_client(&parent, true);
    manager.mcp_authorize_client(&first, true);
    assert!(manager.mcp_approval_authorization(&first).is_err());
    let stale = manager.mcp_approved_profile_delete(request.clone(), Value::Null, authority);
    assert_eq!(stale["ok"], false, "{stale}");
    assert!(stale["error"].as_str().unwrap().contains("authorization"));
    let second = child();
    manager
        .mcp_authorize_assistant_child(&second, &parent)
        .unwrap();
    let fresh = manager.mcp_approval_authorization(&second).unwrap();
    let mut request = request;
    request["clientId"] = json!(second);
    let deleted = manager.mcp_approved_profile_delete(request, Value::Null, fresh);
    assert_eq!(deleted["ok"], true, "{deleted}");
    manager.mcp_retire_assistant_client(&first);
    manager.mcp_retire_assistant_client(&second);
    manager.shutdown();
}

#[test]
fn parent_revocation_serializes_with_a_child_native_commit_guard() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let parent = crate::mcp_tools::native_client("parent-commit-race");
    let child = child();
    manager.mcp_authorize_client(&parent, true);
    manager
        .mcp_authorize_assistant_child(&child, &parent)
        .unwrap();
    let authority = manager.mcp_approval_authorization(&child).unwrap();
    let admitted = manager.mcp_authorization_guard(Some(&authority)).unwrap();
    let revoking = manager.clone();
    let (started, waiting) = std::sync::mpsc::channel();
    let (finished, revoked) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        started.send(()).unwrap();
        revoking.mcp_authorize_client(&parent, false);
        finished.send(()).unwrap();
    });
    waiting
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    assert!(revoked.try_recv().is_err());
    drop(admitted);
    revoked
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    worker.join().unwrap();
    assert!(manager.check_mcp_authorization(Some(&authority)).is_err());
    manager.mcp_retire_assistant_client(&child);
    manager.shutdown();
}
