use super::*;

#[derive(Default)]
struct Registration {
    writes: usize,
    readbacks: usize,
}

#[test]
fn restored_runtime_denies_a_staged_autostart_without_touching_registration() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = crate::mcp::Server::open(manager.clone(), None);
    let access = Mutex::new(true);
    let activity = manager.activity_mutation();
    let registration = Mutex::new(Registration::default());
    let record = registration.lock().unwrap();
    assert!(manager.mcp_runtime_open(), "the request was staged while native admission was open");
    {
        let _restore = manager.profile_admission.write().unwrap();
        manager.stop_runtime_for_restore();
    }
    let result = server.desktop_autostart_admission(|| {
        let authority = access.lock().unwrap();
        assert!(*authority, "restore did not revoke the simulated HTTP credential");
        Ok(authority)
    });
    assert!(result.is_err());
    assert_eq!((record.writes, record.readbacks), (0, 0));
    assert!(access.try_lock().is_ok(), "failed native admission retained server authority");
    drop(result);
    drop(record);
    drop(activity);
    server.shutdown();
    manager.shutdown();
}

#[test]
fn autostart_commit_and_readback_keep_state_and_restore_admission_until_before_audit() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = crate::mcp::Server::open(manager.clone(), None);
    let access = Mutex::new(true);
    let activity = manager.activity_mutation();
    let registration = Mutex::new(Registration::default());
    let mut record = registration.lock().unwrap();
    let authority = server.desktop_autostart_admission(|| {
        let state = access.lock().unwrap();
        assert!(manager.profile_admission.try_write().is_ok(), "profile admission preceded server authority");
        Ok(state)
    }).unwrap();
    for readback in [false, true] {
        assert!(access.try_lock().is_err(), "server authority escaped before the native effect finished");
        assert!(manager.profile_admission.try_write().is_err(), "restore overlapped the native effect");
        assert!(manager.mcp_clients.try_lock().is_ok(), "registration held the urgent registry path");
        if readback { record.readbacks += 1; } else { record.writes += 1; }
    }
    drop(authority);
    // The native adapter records its audit after explicitly dropping authority.
    assert!(access.try_lock().is_ok());
    let restore = manager.profile_admission.try_write().unwrap();
    manager.stop_runtime_for_restore();
    drop(restore);
    assert_eq!((record.writes, record.readbacks), (1, 1));
    drop(record);
    drop(activity);
    server.shutdown();
    manager.shutdown();
}

#[test]
fn denied_server_authority_returns_before_waiting_for_profile_admission() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = crate::mcp::Server::open(manager.clone(), None);
    let profile = manager.profile_admission.write().unwrap();
    let (sent, received) = std::sync::mpsc::sync_channel(1);
    let worker = {
        let server = server.clone();
        std::thread::spawn(move || {
            let result = server.desktop_autostart_admission(|| Err::<(), _>("Retired caller.".into()));
            sent.send(result.err()).unwrap();
        })
    };
    let rejected = received.recv_timeout(std::time::Duration::from_secs(2));
    drop(profile);
    worker.join().unwrap();
    assert_eq!(rejected.unwrap().as_deref(), Some("Retired caller."));
    server.shutdown();
    manager.shutdown();
}
