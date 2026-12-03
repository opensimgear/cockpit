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
