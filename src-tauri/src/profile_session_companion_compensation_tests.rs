//! Durable phase-admission failure after the actual native peer acquired a panel.
use super::*;
use crate::profile_session::{ApplyPhase, Coordinator, State};

#[test]
fn phase_journal_failure_after_panel_acquisition_compensates_without_restart_replay() {
    let fixture = NativeFixture::new();
    let journal = fixture._directory.path().join("profile-session.json");
    let original = fixture
        .hub
        .assignment_snapshot(&["instance".into()])
        .unwrap();
    let mut coordinator = Coordinator::new(fixture.host(), Some(journal.clone()));
    // Start is journaled only after Acquire, Baseline and Visibility complete;
    // this native host has therefore acquired and baselined the real peer.
    coordinator.fail_save_when_attempting(ApplyPhase::Start);

    let error = coordinator.apply(fixture.candidate(false)).unwrap_err();
    assert!(error.contains("journal failure before phase admission"), "{error}");
    assert_eq!(coordinator.status().state, State::RecoveryNeeded);
    assert!(coordinator.status().owner.is_none());
    assert_eq!(
        fixture.hub.assignment_snapshot(&["instance".into()]).unwrap(),
        original,
        "Compensation must restore the exact original assignment"
    );
    let saved: Value = serde_json::from_slice(
        &osg_persistence::test_support::read_evidence(&journal, "recovery-profile").unwrap(),
    )
    .unwrap();
    assert!(saved["active"].is_null());
    assert!(saved["pending"].is_null());
    drop(coordinator);

    let mut restarted = Coordinator::new(fixture.host(), Some(journal));
    assert_eq!(restarted.status().state, State::Stopped);
    assert!(restarted.status().owner.is_none());
    restarted.poll().unwrap();
    restarted.recover().unwrap();
    assert_eq!(restarted.status().state, State::Stopped);
    assert!(restarted.status().owner.is_none());
    assert_eq!(
        fixture.hub.assignment_snapshot(&["instance".into()]).unwrap(),
        original,
        "Reopening and explicit recovery must never replay the compensated panel"
    );
}

#[test]
fn baseline_admission_failure_after_native_panel_acquisition_compensates_without_replay() {
    let fixture = NativeFixture::new();
    let journal = fixture._directory.path().join("profile-session.json");
    let original = fixture
        .hub
        .assignment_snapshot(&["instance".into()])
        .unwrap();
    let mut coordinator = Coordinator::new(fixture.host(), Some(journal.clone()));
    // The coordinator saves Baseline admission only after Acquire returned.
    // Acquire replaces this actual peer's assignment before the next phase.
    coordinator.fail_save_when_attempting(ApplyPhase::Baseline);

    let error = coordinator.apply(fixture.candidate(false)).unwrap_err();
    assert!(
        error.contains("journal failure before phase admission"),
        "{error}"
    );
    assert_eq!(coordinator.status().state, State::RecoveryNeeded);
    assert!(coordinator.status().owner.is_none());
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap(),
        original,
        "Compensation must restore the exact prior peer assignment and ownership"
    );
    let saved: Value = serde_json::from_slice(
        &osg_persistence::test_support::read_evidence(&journal, "recovery-profile").unwrap(),
    )
    .unwrap();
    assert!(saved["active"].is_null());
    assert!(saved["pending"].is_null());
    drop(coordinator);

    let mut restarted = Coordinator::new(fixture.host(), Some(journal));
    assert_eq!(restarted.status().state, State::Stopped);
    assert!(restarted.status().owner.is_none());
    restarted.poll().unwrap();
    restarted.recover().unwrap();
    assert_eq!(restarted.status().state, State::Stopped);
    assert!(restarted.status().owner.is_none());
    assert_eq!(
        fixture
            .hub
            .assignment_snapshot(&["instance".into()])
            .unwrap(),
        original,
        "Reopen and explicit recovery must not replay the compensated peer assignment"
    );
}

#[test]
fn external_assignment_during_baseline_is_not_overwritten_by_compensation() {
    let fixture = NativeFixture::new();
    let journal = fixture._directory.path().join("profile-session.json");
    let original = fixture.hub.assignment_snapshot(&["instance".into()]).unwrap();
    fixture.baseline_delay_ms.store(10_000, Ordering::Release);
    let waiting = fixture.baseline_waiting.clone();
    let hub = fixture.hub.clone();
    // A third publication makes the external write distinguishable from both
    // the original baseline and the incoming profile, without exposing stamps.
    let mut upload: PublicationUpload = serde_json::from_str(include_str!(
        "../../crates/companion-service/tests/fixtures/c1-flight-publication.json"
    )).unwrap();
    upload.canonical_document = upload.canonical_document.replace("Flight instruments", "External operator panel");
    use sha2::{Digest, Sha256};
    upload.publication_hash = format!("sha256:{:x}", Sha256::digest(upload.canonical_document.as_bytes()));
    upload.capability_fingerprint = None;
    let external_hash = upload.publication_hash.clone();
    let mut publish = serde_json::to_value(upload).unwrap();
    publish["command"] = json!("companion_publish");
    crate::retain_companion_test_fixture(&fixture.hub, &publish).unwrap();
    let takeover = std::thread::spawn(move || {
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while !waiting.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "incoming peer never entered baseline wait");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let acquired = hub.assignment_snapshot(&["instance".into()]).unwrap();
        hub.command(&json!({"command":"companion_assign","instanceId":"instance",
            "companionId":"screen","publicationHash":external_hash})).unwrap();
        let external = hub.assignment_snapshot(&["instance".into()]).unwrap();
        (acquired, external)
    });
    let mut coordinator = Coordinator::new(fixture.host(), Some(journal.clone()));
    let result = coordinator.apply(fixture.candidate(false));
    let (acquired, external) = takeover.join().unwrap();
    assert_ne!(acquired, original, "the incoming assignment must actually be acquired");
    assert_ne!(external, acquired, "operator assignment must differ from the incoming profile");
    assert_ne!(external, original, "operator assignment must differ from the original baseline");
    let error = result.expect_err("loss of the incoming assignment must reject activation");
    assert!(error.contains("no longer owns the exact companion assignment revision"), "{error}");
    assert_eq!(coordinator.status().state, State::RecoveryNeeded);
    assert!(coordinator.status().owner.is_none());
    assert_eq!(fixture.hub.assignment_snapshot(&["instance".into()]).unwrap(), external,
        "compensation must not overwrite an external owner's assignment");
    let saved: Value = serde_json::from_slice(
        &osg_persistence::test_support::read_evidence(&journal, "recovery-profile").unwrap(),
    ).unwrap();
    assert!(saved["active"].is_null());
    assert!(saved["pending"].is_null());
}

#[test]
fn native_restore_survives_cleanup_journal_failure_and_explicit_recovery_is_idempotent() {
    let fixture = NativeFixture::new();
    let journal = fixture._directory.path().join("profile-session.json");
    let original = fixture
        .hub
        .assignment_snapshot(&["instance".into()])
        .unwrap();
    fixture.baseline_delay_ms.store(10_000, Ordering::Release);
    let waiting = fixture.baseline_waiting.clone();
    let hub = fixture.hub.clone();
    let peer_session = fixture.peer_session.clone();
    let reporter = std::thread::spawn(move || {
        let deadline = Instant::now() + std::time::Duration::from_secs(2);
        while !waiting.load(Ordering::Acquire) {
            assert!(Instant::now() < deadline, "The peer never began loading its replacement panel");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let actual = peer_session.lock().unwrap().clone();
        let reply = hub.handle_wire(json!({
            "version":1,"type":"heartbeat","clientId":actual["clientId"],
            "sessionId":actual["sessionId"],"generation":actual["generation"],
            "publicationHash":actual["publicationHash"],"sequence":"1000000",
            "panelError":true,"operation":{
                "instanceId":"instance","publicationHash":actual["publicationHash"],
                "sessionId":actual["sessionId"],"generation":actual["generation"],
                "phase":"failed","errorCode":"cache_full","retryable":false,
                "message":"Active and incoming images do not fit in flash",
                "completedBytes":0,"totalBytes":65536
            }
        }), "peer", hub.now_ms());
        assert_eq!(reply["ok"], true, "{reply}");
    });

    let mut coordinator = Coordinator::new(fixture.host(), Some(journal.clone()));
    coordinator.fail_save_when_clearing_owned_run();
    let error = coordinator.apply(fixture.candidate(false)).unwrap_err();
    reporter.join().unwrap();
    assert!(error.contains("Injected profile journal cleanup failure"), "{error}");
    assert_eq!(coordinator.status().state, State::RecoveryNeeded);
    assert!(coordinator.status().owner.is_none());
    assert_eq!(fixture.hub.assignment_snapshot(&["instance".into()]).unwrap(), original,
        "Native compensation must restore the exact original assignment before journal cleanup");
    let saved: Value = serde_json::from_slice(
        &osg_persistence::test_support::read_evidence(&journal, "recovery-profile").unwrap(),
    ).unwrap();
    assert!(saved["pending"].is_object(), "Failed cleanup must retain durable recovery evidence");
    assert!(saved["active"].is_null());
    assert!(saved["pending"]["incoming"]["attempted"].as_array().unwrap()
        .iter().any(|phase| phase == "acquire"),
        "The durable pending intent must record native panel acquisition before recovery");
    drop(coordinator);

    let mut restarted = Coordinator::new(fixture.host(), Some(journal.clone()));
    assert_eq!(restarted.status().state, State::RecoveryNeeded);
    assert!(restarted.status().owner.is_none());
    restarted.recover().unwrap();
    assert_eq!(restarted.status().state, State::Stopped);
    assert!(restarted.status().owner.is_none());
    assert_eq!(fixture.hub.assignment_snapshot(&["instance".into()]).unwrap(), original,
        "Explicit recovery must be safe after the native restore already succeeded");
    let saved: Value = serde_json::from_slice(
        &osg_persistence::test_support::read_evidence(&journal, "recovery-profile").unwrap(),
    ).unwrap();
    assert!(saved["pending"].is_null());
    assert!(saved["active"].is_null());
    restarted.poll().unwrap();
    assert!(restarted.status().owner.is_none(), "Recovery must never replay the profile");
}
