use super::*;

#[test]
fn retired_assistant_request_cannot_advance_profile_epoch_or_cancel_new_activation() {
    let manager = GatewayManager::mcp_test_manager();
    let client = crate::mcp_tools::native_client(&format!(
        "{}{}", crate::mcp_tools::ASSISTANT_RUN_PREFIX, uuid::Uuid::new_v4()
    ));
    manager.mcp_authorize_client(&client, true);
    let stale = manager.mcp_approval_authorization(&client).unwrap();
    manager.mcp_retire_assistant_client(&client);

    let activation = uuid::Uuid::new_v4().to_string();
    let epoch = manager.begin_profile_activation(&json!({
        "activationId": activation,
        "clientId": "cockpit-live-profile-owner",
        "id": osg_profiles::DEFAULT_PROFILE_ID,
    })).unwrap();
    for (command, key) in [
        ("profile_stop", "activationId"),
        ("profile_activation_cancel", "activationId"),
        ("profile_input_learn_cancel", "learnId"),
        ("game_process_monitor_cancel", "gameId"),
    ] {
        let mut request = json!({"command": command, "clientId": client});
        request[key] = json!(activation);
        let denied = manager.request_dispatch(request, None, true, Some(stale.clone()));
        assert_eq!(denied["ok"], false, "{command}: {denied}");
        assert!(denied["error"].as_str().unwrap().contains("revoked"), "{command}: {denied}");
        assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire), epoch, "{command}");
    }

    let stopped = manager.request_dispatch(json!({
        "command": "profile_activation_cancel",
        "clientId": "cockpit-live-profile-owner",
        "activationId": activation
    }), None, false, None);
    assert_eq!(stopped["ok"], true, "{stopped}");
    assert_ne!(manager.profile_admission_epoch.load(Ordering::Acquire), epoch);
}

#[test]
fn retirement_during_learning_capture_prevents_publishing_its_result() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let client = crate::mcp_tools::native_client(&format!(
        "{}{}", crate::mcp_tools::ASSISTANT_RUN_PREFIX, uuid::Uuid::new_v4()
    ));
    manager.mcp_authorize_client(&client, true);
    let authority = manager.mcp_approval_authorization(&client).unwrap();
    let gate = Arc::new(std::sync::Barrier::new(2));
    let (learning, source) = crate::profile_input_learning::manager_fixture(
        manager.profile_admission_epoch.clone(), Some(gate.clone()),
    );
    let worker_manager = manager.clone();
    let pending = std::thread::spawn(move || {
        learning.start_at_admitted(
            source["resourceId"].as_str().unwrap(),
            source["generation"].as_str().unwrap(),
            source["capabilityRevision"].as_str().unwrap(),
            worker_manager.profile_admission_epoch.load(Ordering::Acquire),
            || worker_manager.mcp_authorization_guard(Some(&authority)),
        )
    });
    gate.wait();
    manager.mcp_retire_assistant_client(&client);
    gate.wait();
    assert!(pending.join().unwrap().unwrap_err().contains("revoked"));
}
