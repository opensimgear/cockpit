use super::*;

#[test]
fn listener_baseline_is_complete_passive_and_narrow() {
    let root = crate::test_directory();
    let path = root.path().join("absent");
    let runtime = Runtime::new(Some(path.clone()), Arc::new(CompanionProvider::new(Arc::new(||1))));
    let observations = crate::observations::Runtime::new();
    runtime.observe_listener(&observations).unwrap();
    for audience in ["ui", "browser", "mcp"] {
        let mut reader = observations.broker().subscribe(audience, audience, "companion.listener").unwrap();
        let frame = reader.try_recv().unwrap().unwrap();
        assert_eq!(frame.revision, "1");
        let payload = frame.payload.unwrap();
        assert_eq!(payload, runtime.inventory(true).unwrap());
        assert_eq!(payload.as_object().unwrap().len(), 2);
        assert_eq!(payload["listener"]["settingsRevision"], 0);
        assert_eq!(payload["listener"]["enabled"], false);
        assert!(payload["interfaces"].is_array());
        assert!(reader.try_recv().unwrap().is_none());
    }
    assert!(runtime.services.get().is_none());
    assert!(runtime.metadata.get().is_none());
    assert!(!path.exists());
}

#[test]
fn listener_saved_baseline_and_disable_publish_exact_commits_without_transport() {
    let root = crate::test_directory();
    let saved = crate::companion_settings::Listener::open(root.path()).unwrap();
    let config = ServerConfig { bind:"127.0.0.1:19443".parse().unwrap(), advertised_host:"127.0.0.1".into(), discovery:false };
    saved.save(Some(config.clone()), Some(0)).unwrap();
    let runtime = Runtime::new(Some(root.path().into()), Arc::new(CompanionProvider::new(Arc::new(||1))));
    let observations = crate::observations::Runtime::new();
    runtime.observe_listener(&observations).unwrap();
    let mut reader = observations.broker().subscribe("saved", "mcp", "companion.listener").unwrap();
    let baseline = reader.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(baseline["listener"]["settingsRevision"], 1);
    assert_eq!(baseline["listener"]["config"], json!(config));
    assert_eq!(baseline["listener"]["configuredEnabled"], true);
    let request = json!({"command":"companion_disable","clientId":"test","companion":{"expectedSettingsRevision":1}});
    let plan = runtime.listener_approval_preview(&request).unwrap();
    let admission = std::sync::atomic::AtomicUsize::new(0);
    assert!(runtime.listener_change_admitted(&plan, || {
        if admission.fetch_add(1, Ordering::SeqCst) == 0 { Ok(()) } else { Err("commit denied".into()) }
    }).is_err());
    assert!(reader.try_recv().unwrap().is_none());
    assert_eq!(saved.refresh().unwrap().0, 1);
    let committed = runtime.listener_change_admitted(&plan, || Ok(())).unwrap();
    let frame = reader.try_recv().unwrap().unwrap();
    assert_eq!(frame.payload.as_ref().unwrap()["listener"], committed);
    assert_eq!(committed["settingsRevision"], 2);
    assert_eq!(committed["config"], Value::Null);
    assert!(runtime.listener_change_admitted(&plan, || Ok(())).is_err());
    assert!(reader.try_recv().unwrap().is_none());
    assert!(runtime.services.get().is_none());
    assert!(runtime.metadata.get().is_none());
}

#[test]
fn unavailable_listener_baseline_and_recovery_never_invent_settings() {
    let runtime = runtime();
    runtime.stopped.store(true, Ordering::SeqCst);
    let observations = crate::observations::Runtime::new();
    runtime.observe_listener(&observations).unwrap();
    let mut reader = observations.broker().subscribe("unavailable", "mcp", "companion.listener").unwrap();
    let unavailable = json!({"listener":null,"interfaces":[]});
    assert_eq!(reader.try_recv().unwrap().unwrap().payload, Some(unavailable.clone()));
    runtime.notify_listener(Err("private storage diagnostic"));
    assert!(reader.try_recv().unwrap().is_none());
    runtime.stopped.store(false, Ordering::SeqCst);
    runtime.notify_listener(Err("no transport"));
    assert_eq!(reader.try_recv().unwrap().unwrap().payload, Some(runtime.inventory(true).unwrap()));
    runtime.notify_listener(Err("no transport"));
    assert!(reader.try_recv().unwrap().is_none());
    runtime.stopped.store(true, Ordering::SeqCst);
    runtime.notify_listener(Err("private storage diagnostic"));
    assert_eq!(reader.try_recv().unwrap().unwrap().payload, Some(unavailable));
    assert!(runtime.services.get().is_none());
    assert!(runtime.metadata.get().is_none());
}

#[test]
fn unreadable_saved_listener_publishes_unavailable_without_startup_side_effects() {
    let root = crate::test_directory();
    let anchor = root.path().join("companion-host-state.dpapi");
    crate::persistence::test_support::record(&anchor, "companion", "listener", b"invalid listener settings");
    let runtime = Runtime::new(Some(root.path().into()), Arc::new(CompanionProvider::new(Arc::new(||1))));
    let observations = crate::observations::Runtime::new();
    runtime.observe_listener(&observations).unwrap();
    let mut reader = observations.broker().subscribe("corrupt", "mcp", "companion.listener").unwrap();
    assert_eq!(reader.try_recv().unwrap().unwrap().payload, Some(json!({"listener":null,"interfaces":[]})));
    assert!(runtime.services.get().is_none());
    assert!(runtime.metadata.get().is_none());
    let database = osg_persistence::Database::for_namespace(&anchor).unwrap();
    assert_eq!(database.read("companion", "listener").unwrap().unwrap().payload, b"invalid listener settings");
    assert!(database.read("secrets", "companion-identity").unwrap().is_none());
}

#[test]
fn external_service_error_refresh_waits_for_commit_and_retains_its_latest_state() {
    let root = crate::test_directory();
    let saved = crate::companion_settings::Listener::open(root.path()).unwrap();
    saved.save(Some(ServerConfig { bind:"127.0.0.1:19443".parse().unwrap(), advertised_host:"127.0.0.1".into(), discovery:false }), Some(0)).unwrap();
    let runtime = Arc::new(Runtime::new(Some(root.path().into()), Arc::new(CompanionProvider::new(Arc::new(||1)))));
    assert!(runtime.services.set(Err("TLS unavailable".into())).is_ok());
    let observations = crate::observations::Runtime::new();
    runtime.observe_listener(&observations).unwrap();
    let mut reader = observations.broker().subscribe("concurrent", "mcp", "companion.listener").unwrap();
    reader.try_recv().unwrap().unwrap();
    let gate = runtime.listener_gate.lock().unwrap();
    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let worker_runtime = runtime.clone();
    let worker = std::thread::spawn(move || {
        started_tx.send(()).unwrap();
        worker_runtime.refresh_listener_after_service_error();
        done_tx.send(()).unwrap();
    });
    started_rx.recv().unwrap();
    assert!(done_rx.recv_timeout(Duration::from_millis(50)).is_err(), "refresh must hold the lifecycle gate for capture and publication");
    saved.save(None, Some(1)).unwrap();
    let committed = runtime.listener_inventory_state().unwrap();
    runtime.notify_saved_listener(committed.clone());
    assert_eq!(reader.try_recv().unwrap().unwrap().payload.as_ref().unwrap()["listener"], committed);
    drop(gate);
    done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    worker.join().unwrap();
    assert!(reader.try_recv().unwrap().is_none(), "refresh cannot restore an older captured revision");
    let plan = runtime.listener_approval_preview(&json!({"command":"companion_disable","clientId":"test","companion":{"expectedSettingsRevision":2}})).unwrap();
    let disabled = runtime.listener_change_admitted(&plan, || Ok(())).unwrap();
    assert_eq!(disabled, runtime.listener_inventory_state().unwrap());
    assert_eq!(reader.try_recv().unwrap().unwrap().payload.as_ref().unwrap()["listener"], disabled);
}
