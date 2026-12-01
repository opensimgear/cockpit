use super::*;
use crate::persistence::{test_support, StateStorage};
use std::{collections::BTreeSet, sync::atomic::AtomicUsize};

#[derive(Default)]
struct RevocationSink {
    live: Sink,
    removals: AtomicUsize,
    fail_loss: AtomicBool,
    fail_remove: AtomicBool,
    panic_loss: AtomicBool,
}
impl SourceSink for RevocationSink {
    fn register(&self, definition: SourceDefinition) -> Result<(), String> {
        self.live.register(definition)
    }
    fn baseline(
        &self,
        token: &SourceToken,
        sequence: u64,
        changes: &[SourceChange],
    ) -> Result<(), String> {
        self.live.baseline(token, sequence, changes)
    }
    fn changes(
        &self,
        token: &SourceToken,
        sequence: u64,
        changes: &[SourceChange],
    ) -> Result<(), String> {
        self.live.changes(token, sequence, changes)
    }
    fn loss(&self, token: &SourceToken) -> Result<(), String> {
        assert!(
            !self.panic_loss.load(Ordering::SeqCst),
            "interrupted source cleanup"
        );
        if self.fail_loss.load(Ordering::SeqCst) {
            return Err("loss failed".into());
        }
        self.live.loss(token)
    }
    fn unregister(&self, instance: &str) -> Result<(), String> {
        self.removals.fetch_add(1, Ordering::SeqCst);
        if self.fail_remove.load(Ordering::SeqCst) {
            return Err("unregister failed".into());
        }
        self.live.defs.lock().unwrap().remove(instance);
        Ok(())
    }
}
fn setup(storage: Arc<dyn StateStorage>) -> (Hub, Arc<RevocationSink>, String, Value, Publication) {
    let sink = Arc::new(RevocationSink::default());
    let hub = Hub::with_storage(storage, sink.clone()).unwrap();
    let token = paired(&hub, "screen");
    let publication = publish(
        &hub,
        serde_json::from_str(include_str!(
            "../tests/fixtures/compiled-toggle-publication.json"
        ))
        .unwrap(),
    );
    assign(&hub, "screen", "panel", &publication.publication_hash);
    assert_eq!(
        wire(&hub, "screen-link", json!({"type":"auth","token":token}))["ok"],
        true
    );
    let capabilities = json!({"version":1,"id":"browser-raster-v1","rasterFormats":["rgb565le-a8"],"maxWidth":2048,"maxHeight":2048,"maxFrames":4096,"maxAssetBytes":2097152,"maxTotalBytes":8388608,"maxResidentBytes":67108864,"motion":true,"audio":true,"audioFormats":["wav-pcm16"]});
    let opened = wire(
        &hub,
        "screen-link",
        json!({"type":"open","instanceId":"panel","widgetCapabilities":capabilities}),
    );
    assert_eq!(opened["ok"], true, "{opened}");
    assert_eq!(
        baseline(&hub, "screen-link", &opened, &publication)["ok"],
        true
    );
    (hub, sink, token, opened, publication)
}
fn preview(hub: &Hub) -> CompanionRevocation {
    let status = operator(hub, json!({"command":"companion_status"}));
    hub.companion_revocation_preview("screen", status["snapshotToken"].as_str().unwrap())
        .unwrap()
}
fn preserved(hub: &Hub, sink: &RevocationSink, events: usize) {
    assert_eq!(sink.live.events.lock().unwrap().len(), events);
    assert_eq!(sink.removals.load(Ordering::SeqCst), 0);
    assert!(sink.live.owners.lock().unwrap().contains_key("panel"));
    assert!(sink.live.defs.lock().unwrap().contains_key("panel"));
    assert_eq!(
        hub.resource_instance_ids(),
        BTreeSet::from(["panel".to_owned()])
    );
    let status = operator(hub, json!({"command":"companion_status"}));
    assert_eq!(status["instances"][0]["armed"], true);
    assert_eq!(status["clients"][0]["connected"], true);
}

#[test]
fn revocation_preview_is_passive_exact_and_credential_free() {
    let (hub, sink, token, _, _) = setup(Arc::new(Memory::default()));
    let before = operator(&hub, json!({"command":"companion_status"}));
    let plan = preview(&hub);
    assert_eq!(plan.companion_id(), "screen");
    assert_eq!(plan.name(), "screen");
    assert_eq!(plan.assignment_count(), 1);
    assert!(plan.revision() > 0);
    assert!(!plan.is_offline());
    let display = json!({"companionId":plan.companion_id(),"name":plan.name(),"assignmentCount":plan.assignment_count(),"revision":plan.revision()}).to_string();
    assert!(!display.contains(&token));
    assert!(!display.contains(&hash(token.as_bytes())));
    assert_eq!(
        operator(&hub, json!({"command":"companion_status"})),
        before
    );
    assert!(hub.companion_revocation_preview("screen", "stale").is_err());
    assert!(hub
        .companion_revocation_preview("missing", before["snapshotToken"].as_str().unwrap())
        .is_err());
    assert_eq!(sink.removals.load(Ordering::SeqCst), 0);
}

#[test]
fn offline_revocation_snapshot_rejects_a_reconnected_companion() {
    let (hub, _, token, _, _) = setup(Arc::new(Memory::default()));
    hub.disconnect_connection("screen-link", hub.now_ms());
    let plan = preview(&hub);
    assert!(plan.is_offline());
    assert_eq!(
        wire(&hub, "reconnected", json!({"type":"auth","token":token}))["ok"],
        true
    );
    assert!(!preview(&hub).is_offline());
    assert!(hub
        .companion_revoke_admitted(&plan, || panic!("stale revocation was admitted"))
        .is_err());
}

#[test]
fn revocation_denial_and_storage_failure_have_no_live_effects() {
    for storage_failure in [false, true] {
        let memory = Arc::new(Memory::default());
        let (hub, sink, _, opened, publication) = setup(memory.clone());
        let plan = preview(&hub);
        let bytes = memory.value.lock().unwrap().clone();
        let events = sink.live.events.lock().unwrap().len();
        memory.fail.store(storage_failure, Ordering::SeqCst);
        let result = hub.companion_revoke_admitted(&plan, || {
            if storage_failure {
                Ok(())
            } else {
                Err("denied".into())
            }
        });
        assert!(result.is_err());
        assert_eq!(*memory.value.lock().unwrap(), bytes);
        preserved(&hub, &sink, events);
        assert_eq!(
            wire(&hub, "screen-link", input(&opened, &publication, "1"))["ok"],
            true
        );
    }
}

#[test]
fn changed_host_authority_or_runtime_effects_reject_before_admission() {
    for change in ["rename", "assignment", "connection", "arm", "runtime"] {
        let memory = Arc::new(Memory::default());
        let (hub, sink, token, opened, _) = setup(memory.clone());
        let plan = preview(&hub);
        let target = if change == "runtime" {
            Hub::with_storage(memory.clone(), Arc::new(NullSourceSink)).unwrap()
        } else {
            hub.clone()
        };
        match change {
            "rename" => {
                operator(
                    &hub,
                    json!({"command":"companion_update","companionId":"screen","name":"Changed"}),
                );
            }
            "assignment" => {
                operator(
                    &hub,
                    json!({"command":"companion_takeover","instanceId":"panel"}),
                );
            }
            "connection" => {
                assert_eq!(
                    wire(&hub, "second-link", json!({"type":"auth","token":token}))["ok"],
                    true
                );
            }
            "arm" => {
                operator(
                    &hub,
                    json!({"command":"companion_disconnect","instanceId":"panel"}),
                );
            }
            _ => {}
        }
        let before = memory.value.lock().unwrap().clone();
        let events = sink.live.events.lock().unwrap().len();
        let admitted = AtomicBool::new(false);
        assert!(
            target
                .companion_revoke_admitted(&plan, || {
                    admitted.store(true, Ordering::SeqCst);
                    Ok(())
                })
                .is_err(),
            "{change}: {opened}"
        );
        assert!(!admitted.load(Ordering::SeqCst));
        assert_eq!(*memory.value.lock().unwrap(), before);
        assert_eq!(sink.live.events.lock().unwrap().len(), events);
        assert_eq!(sink.removals.load(Ordering::SeqCst), 0);
    }
}

#[test]
fn revocation_persists_then_retires_exact_authority_and_old_credential() {
    let memory = Arc::new(Memory::default());
    let (hub, sink, token, opened, publication) = setup(memory.clone());
    let plan = preview(&hub);
    let (result, successor) = hub
        .companion_revoke_admitted_with_snapshot(&plan, || Ok(()))
        .unwrap();
    assert_eq!(result, json!({"revoked":true}));
    assert_eq!(
        operator(&hub, json!({"command":"companion_status"}))["snapshotToken"],
        successor
    );
    assert!(sink.live.owners.lock().unwrap().is_empty());
    assert!(sink.live.defs.lock().unwrap().is_empty());
    assert_eq!(sink.removals.load(Ordering::SeqCst), 1);
    assert!(hub.resource_instance_ids().is_empty());
    assert_eq!(
        wire(&hub, "new-link", json!({"type":"auth","token":token}))["ok"],
        false
    );
    assert_eq!(
        wire(&hub, "screen-link", input(&opened, &publication, "1"))["ok"],
        false
    );
    assert!(hub.companion_revoke_admitted(&plan, || Ok(())).is_err());
    let reopened = Hub::with_storage(memory, Arc::new(NullSourceSink)).unwrap();
    assert!(
        operator(&reopened, json!({"command":"companion_status"}))["clients"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn committed_revocation_reports_all_cleanup_failures_without_restoring_authority() {
    let memory = Arc::new(Memory::default());
    let (hub, sink, token, _, _) = setup(memory.clone());
    sink.fail_loss.store(true, Ordering::SeqCst);
    sink.fail_remove.store(true, Ordering::SeqCst);
    let result = hub
        .companion_revoke_admitted(&preview(&hub), || Ok(()))
        .unwrap();
    assert_eq!(result["revoked"], true);
    let diagnostic = result["cleanupDiagnostic"].as_str().unwrap();
    assert!(diagnostic.contains("committed"));
    assert!(diagnostic.contains("loss failed"));
    assert!(diagnostic.contains("unregister failed"));
    assert_eq!(
        operator(&hub, json!({"command":"companion_status"}))["diagnostic"],
        diagnostic
    );
    assert!(hub.resource_instance_ids().is_empty());
    assert_eq!(
        wire(&hub, "new-link", json!({"type":"auth","token":token}))["ok"],
        false
    );
    assert!(Hub::with_storage(memory, Arc::new(NullSourceSink))
        .unwrap()
        .resource_instance_ids()
        .is_empty());
}

#[test]
fn interrupted_cleanup_cannot_reopen_a_committed_credential() {
    let memory = Arc::new(Memory::default());
    let (hub, sink, token, opened, publication) = setup(memory.clone());
    let plan = preview(&hub);
    sink.panic_loss.store(true, Ordering::SeqCst);
    let interrupted = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        hub.companion_revoke_admitted(&plan, || Ok(()))
    }));
    assert!(interrupted.is_err());
    assert_eq!(
        wire(&hub, "new-link", json!({"type":"auth","token":token}))["ok"],
        false
    );
    assert_eq!(
        wire(&hub, "screen-link", input(&opened, &publication, "1"))["ok"],
        false
    );
    assert!(hub.resource_instance_ids().is_empty());
    assert!(Hub::with_storage(memory, Arc::new(NullSourceSink))
        .unwrap()
        .resource_instance_ids()
        .is_empty());
}

#[test]
fn sqlite_writer_wait_rechecks_admission_and_preserves_live_state_on_denial() {
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let anchor = dir.path().join("companion-host-state.dpapi");
    let database = osg_persistence::Database::for_namespace(&anchor).unwrap();
    let (hub, sink, _, _, _) = setup(Arc::new(test_support::store(anchor)));
    let plan = preview(&hub);
    let before = database.revision("secrets", "companion-host").unwrap();
    let events = sink.live.events.lock().unwrap().len();
    let writer = osg_persistence::test_support::hold_writer(&database).unwrap();
    let valid = Arc::new(AtomicBool::new(true));
    let valid_at_commit = valid.clone();
    let worker_hub = hub.clone();
    let (started, receiving) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        started.send(()).unwrap();
        worker_hub.companion_revoke_admitted(&plan, || {
            if valid_at_commit.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err("approval expired".into())
            }
        })
    });
    receiving.recv().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(40));
    // Inspect the external sink without contending for Hub's commit lock.
    assert!(sink.live.owners.lock().unwrap().contains_key("panel"));
    assert!(sink.live.defs.lock().unwrap().contains_key("panel"));
    assert_eq!(sink.live.events.lock().unwrap().len(), events);
    assert_eq!(sink.removals.load(Ordering::SeqCst), 0);
    valid.store(false, Ordering::SeqCst);
    drop(writer);
    assert!(worker.join().unwrap().unwrap_err().contains("expired"));
    assert_eq!(
        database.revision("secrets", "companion-host").unwrap(),
        before
    );
    preserved(&hub, &sink, events);
}
