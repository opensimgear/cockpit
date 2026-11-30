use super::*;
use crate::persistence::{test_support, StateStorage};
use std::sync::atomic::AtomicUsize;

#[derive(Default)]
struct AssignmentSink {
    live: Sink,
    calls: AtomicUsize,
    fail: AtomicBool,
    committed: Mutex<Option<(Arc<Memory>, Option<String>)>>,
}
impl AssignmentSink {
    fn callback(&self) -> Result<(), String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if let Some((memory, expected)) = &*self.committed.lock().unwrap() {
            let saved: Value = serde_json::from_slice(memory.value.lock().unwrap().as_ref().unwrap()).unwrap();
            let assignment = saved["instances"].as_array().unwrap().iter()
                .find(|item| item["instanceId"] == "panel");
            assert_eq!(assignment.map(|item| item["companionId"].as_str().unwrap().to_owned()), *expected);
        }
        if self.fail.load(Ordering::SeqCst) { Err("untrusted callback payload".repeat(1024)) }
        else { Ok(()) }
    }
}
impl SourceSink for AssignmentSink {
    fn register(&self, definition: SourceDefinition) -> Result<(), String> {
        self.callback()?;
        self.live.register(definition)
    }
    fn unregister(&self, instance: &str) -> Result<(), String> {
        self.callback()?;
        self.live.defs.lock().unwrap().remove(instance);
        Ok(())
    }
    fn baseline(&self, token: &SourceToken, sequence: u64, changes: &[SourceChange]) -> Result<(), String> {
        self.live.baseline(token, sequence, changes)
    }
    fn changes(&self, token: &SourceToken, sequence: u64, changes: &[SourceChange]) -> Result<(), String> {
        self.live.changes(token, sequence, changes)
    }
    fn loss(&self, token: &SourceToken) -> Result<(), String> {
        self.callback()?;
        self.live.loss(token)
    }
}
fn setup(storage: Arc<dyn StateStorage>) -> (Hub, Arc<AssignmentSink>, String, Value, Publication) {
    let sink = Arc::new(AssignmentSink::default());
    let hub = Hub::with_storage(storage, sink.clone()).unwrap();
    let token = paired(&hub, "source");
    paired(&hub, "target");
    let publication = publish(&hub, fixture());
    assign(&hub, "source", "panel", &publication.publication_hash);
    let opened = connect(&hub, "source-link", &token, "panel");
    assert_eq!(baseline(&hub, "source-link", &opened, &publication)["ok"], true);
    (hub, sink, token, opened, publication)
}
fn request(hub: &Hub, command: &str, publication: &Publication) -> Value {
    let status = operator(hub, json!({"command":"companion_status"}));
    let mut value = json!({"command":command,"clientId":"operator","instanceId":"panel","expectedHostToken":status["snapshotToken"]});
    if command != "companion_unassign" { value["companionId"] = json!("target"); }
    if command == "companion_assign" { value["publicationHash"] = json!(publication.publication_hash); }
    value
}
fn preview(hub: &Hub, command: &str, publication: &Publication) -> CompanionAssignmentChange {
    hub.companion_assignment_preview(&request(hub, command, publication)).unwrap()
}

#[test]
fn assignment_preview_is_passive_strict_and_credential_free() {
    let (hub, sink, token, _, publication) = setup(Arc::new(Memory::default()));
    let before = operator(&hub, json!({"command":"companion_status"}));
    let calls = sink.calls.load(Ordering::SeqCst);
    for command in ["companion_assign", "companion_takeover", "companion_unassign"] {
        let plan = preview(&hub, command, &publication);
        assert_eq!(plan.command(), command);
        assert_eq!(plan.requester(), "operator");
        assert_eq!(plan.instance_id(), "panel");
        assert!(plan.revision() > 0);
        assert_eq!(plan.companion_id(), (command != "companion_unassign").then_some("target"));
        assert_eq!(plan.publication_hash(), (command != "companion_unassign").then_some(publication.publication_hash.as_str()));
        assert_eq!(plan.target_client().is_some(), command != "companion_unassign");
        assert!(plan.summary().contains("panel"));
        assert!(plan.summary().contains("source"));
        assert!(!plan.summary().contains(&token));
        assert!(!plan.summary().contains(&hash(token.as_bytes())));
    }
    assert_eq!(operator(&hub, json!({"command":"companion_status"})), before);
    assert_eq!(sink.calls.load(Ordering::SeqCst), calls);
    for fault in ["unknown", "client", "instance", "target", "publication", "token", "command", "extra"] {
        let mut value = request(&hub, "companion_assign", &publication);
        match fault {
            "unknown" => value["other"] = json!(true),
            "client" => value["clientId"] = json!("bad/id"),
            "instance" => value["instanceId"] = json!("bad/id"),
            "target" => value["companionId"] = json!("missing"),
            "publication" => value["publicationHash"] = json!("sha256:".to_owned() + &"0".repeat(64)),
            "token" => value["expectedHostToken"] = json!("stale"),
            "command" => value["command"] = json!("companion_disconnect"),
            _ => value["command"] = json!("companion_unassign"),
        }
        assert!(hub.companion_assignment_preview(&value).is_err(), "{fault}");
    }
}

#[test]
fn assignment_summary_escapes_direction_controls_and_accepts_native_requester() {
    let (hub, _, _, _, publication) = setup(Arc::new(Memory::default()));
    operator(&hub, json!({"command":"companion_update","companionId":"target","name":"Target\u{202e}spoof"}));
    let mut value = request(&hub, "companion_assign", &publication);
    value["clientId"] = json!(format!("cockpit-mcp-{}", "a".repeat(64)));
    let plan = hub.companion_assignment_preview(&value).unwrap();
    assert_eq!(plan.requester(), value["clientId"].as_str().unwrap());
    assert!(plan.summary().contains("Target\\u{202e}spoof"));
    assert!(!plan.summary().contains('\u{202e}'));
    assert_eq!(plan.summary().lines().count(), 5);
    assert!(plan.summary().contains(&publication.publication_hash));
}

#[test]
fn native_assignment_can_create_an_instance_and_takeover_checks_retained_panel_and_target() {
    let memory = Arc::new(Memory::default());
    let (hub, _, _, _, publication) = setup(memory.clone());
    let mut value = request(&hub, "companion_assign", &publication);
    value["instanceId"] = json!("new-panel");
    let plan = hub.companion_assignment_preview(&value).unwrap();
    assert!(plan.summary().contains("unassigned"));
    assert_eq!(hub.companion_assignment_admitted(&plan, || Ok(())).unwrap()["assigned"], true);
    let restored = Hub::with_storage(memory, Arc::new(NullSourceSink)).unwrap();
    assert!(restored.companion_assignment_preview(&request(&restored, "companion_takeover", &publication))
        .err().unwrap().contains("Publish"));
    paired_kind(&hub, "usb", "esp32");
    let compiled = publish(&hub, serde_json::from_str(include_str!("../tests/fixtures/compiled-toggle-publication.json")).unwrap());
    assign(&hub, "source", "panel", &compiled.publication_hash);
    for command in ["companion_assign", "companion_takeover"] {
        let mut value = request(&hub, command, &compiled);
        value["companionId"] = json!("usb");
        assert!(hub.companion_assignment_preview(&value).err().unwrap().contains("browser"));
    }
}

#[test]
fn assignment_denial_and_storage_failure_preserve_all_live_effects() {
    for command in ["companion_assign", "companion_takeover", "companion_unassign"] {
        for storage_failure in [false, true] {
            let memory = Arc::new(Memory::default());
            let (hub, sink, _, opened, publication) = setup(memory.clone());
            let plan = preview(&hub, command, &publication);
            let before = memory.value.lock().unwrap().clone();
            let calls = sink.calls.load(Ordering::SeqCst);
            memory.fail.store(storage_failure, Ordering::SeqCst);
            assert!(hub.companion_assignment_admitted(&plan, || {
                if storage_failure { Ok(()) } else { Err("denied".into()) }
            }).is_err());
            assert_eq!(*memory.value.lock().unwrap(), before);
            assert_eq!(sink.calls.load(Ordering::SeqCst), calls);
            assert!(sink.live.owners.lock().unwrap().contains_key("panel"));
            assert_eq!(wire(&hub, "source-link", input(&opened, &publication, "1"))["ok"], true);
        }
    }
}

#[test]
fn assignment_stale_revision_runtime_session_and_pairing_reject_before_admission() {
    for change in ["revision", "session", "connection", "runtime"] {
        let memory = Arc::new(Memory::default());
        let (hub, sink, token, _, publication) = setup(memory.clone());
        let plan = preview(&hub, "companion_takeover", &publication);
        let target = if change == "runtime" {
            Hub::with_storage(memory.clone(), Arc::new(NullSourceSink)).unwrap()
        } else { hub.clone() };
        match change {
            "revision" => { operator(&hub, json!({"command":"companion_update","companionId":"target","name":"Changed"})); }
            "session" => { operator(&hub, json!({"command":"companion_disconnect","instanceId":"panel"})); }
            "connection" => { assert_eq!(wire(&hub, "new-link", json!({"type":"auth","token":token}))["ok"], true); }
            _ => {}
        }
        let before = memory.value.lock().unwrap().clone();
        let calls = sink.calls.load(Ordering::SeqCst);
        let admitted = AtomicBool::new(false);
        assert!(target.companion_assignment_admitted(&plan, || {
            admitted.store(true, Ordering::SeqCst); Ok(())
        }).unwrap_err().contains("changed"));
        assert!(!admitted.load(Ordering::SeqCst));
        assert_eq!(*memory.value.lock().unwrap(), before);
        assert_eq!(sink.calls.load(Ordering::SeqCst), calls);
    }
}

#[test]
fn each_assignment_change_commits_before_callbacks_and_retires_old_sessions() {
    for command in ["companion_assign", "companion_takeover", "companion_unassign"] {
        for fail in [false, true] {
            let memory = Arc::new(Memory::default());
            let (hub, sink, _, opened, publication) = setup(memory.clone());
            let plan = preview(&hub, command, &publication);
            *sink.committed.lock().unwrap() = Some((memory.clone(),
                (command != "companion_unassign").then(|| "target".to_owned())));
            sink.fail.store(fail, Ordering::SeqCst);
            let result = hub.companion_assignment_admitted(&plan, || Ok(())).unwrap();
            let flag = match command { "companion_assign" => "assigned", "companion_takeover" => "takenOver", _ => "unassigned" };
            assert_eq!(result[flag], true);
            if fail {
                let diagnostic = result["cleanupDiagnostic"].as_str().unwrap();
                assert!(diagnostic.contains("committed"));
                assert!(diagnostic.len() < 256);
                assert!(!diagnostic.contains("untrusted"));
            } else { assert!(result.get("cleanupDiagnostic").is_none()); }
            assert_eq!(wire(&hub, "source-link", input(&opened, &publication, "1"))["ok"], false);
            assert!(hub.companion_assignment_admitted(&plan, || Ok(())).is_err());
            let restored = Hub::with_storage(memory, Arc::new(NullSourceSink)).unwrap();
            let status = operator(&restored, json!({"command":"companion_status"}));
            if command == "companion_unassign" { assert_eq!(status["instances"], json!([])); }
            else { assert_eq!(status["instances"][0]["companionId"], "target"); }
        }
    }
}

#[test]
fn sqlite_assignment_wait_rechecks_final_admission_without_source_effects() {
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let anchor = dir.path().join("companion-host-state.dpapi");
    let database = osg_persistence::Database::for_namespace(&anchor).unwrap();
    let (hub, sink, _, _, publication) = setup(Arc::new(test_support::store(anchor)));
    let plan = preview(&hub, "companion_unassign", &publication);
    let before = database.revision("secrets", "companion-host").unwrap();
    let calls = sink.calls.load(Ordering::SeqCst);
    let writer = osg_persistence::test_support::hold_writer(&database).unwrap();
    let valid = Arc::new(AtomicBool::new(true));
    let final_valid = valid.clone();
    let worker = std::thread::spawn(move || hub.companion_assignment_admitted(&plan, || {
        if final_valid.load(Ordering::SeqCst) { Ok(()) } else { Err("approval expired".into()) }
    }));
    std::thread::sleep(std::time::Duration::from_millis(40));
    assert_eq!(sink.calls.load(Ordering::SeqCst), calls);
    assert!(sink.live.owners.lock().unwrap().contains_key("panel"));
    valid.store(false, Ordering::SeqCst);
    drop(writer);
    assert!(worker.join().unwrap().unwrap_err().contains("expired"));
    assert_eq!(database.revision("secrets", "companion-host").unwrap(), before);
    assert_eq!(sink.calls.load(Ordering::SeqCst), calls);
}
