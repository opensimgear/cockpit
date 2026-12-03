use super::*;
use crate::{ProcessIdentity, Scope};
use std::sync::{Arc, Mutex};

fn observed(pid: u32) -> Observation {
    Observation {
        foreground: Some(ProcessIdentity {
            pid,
            created: "123".into(),
            executable: format!("C:\\Target{pid}.exe"),
        }),
        error: None,
    }
}

#[test]
fn stale_final_event_reconciles_actual_return_after_preserving_all_losses() {
    let shared = Shared::new();
    shared.observe(observed(42), false);
    let callbacks = Arc::new(Mutex::new(Vec::new()));
    let recorded = callbacks.clone();
    let watch = shared
        .subscribe(
            1,
            Scope::Application {
                identity: observed(42).foreground.unwrap(),
            },
            Arc::new(move |snapshot| recorded.lock().unwrap().push(snapshot)),
        )
        .unwrap();
    let mut batch = EventBatch::default();
    batch.observe(&shared, observed(43), false, true);
    batch.observe(&shared, observed(44), false, true);
    batch.reconcile(&shared, || {
        assert_eq!(callbacks.lock().unwrap().len(), 2);
        observed(42)
    });
    let snapshot = watch.snapshot().unwrap();
    assert!(snapshot.eligible);
    assert_eq!((snapshot.sequence, snapshot.loss_epoch), (4, 2));
    assert_eq!(
        callbacks
            .lock()
            .unwrap()
            .iter()
            .map(|s| (s.eligible, s.loss_epoch))
            .collect::<Vec<_>>(),
        vec![(false, 1), (false, 2), (true, 2)]
    );
}

#[test]
fn reconciliation_is_idempotent_for_eligible_ineligible_and_failed_observations() {
    for observation in [
        observed(42),
        observed(43),
        Observation::failed("Cannot inspect".into()),
    ] {
        let shared = Shared::new();
        shared.observe(observed(42), false);
        let watch = shared
            .subscribe(
                1,
                Scope::Application {
                    identity: observed(42).foreground.unwrap(),
                },
                Arc::new(|_| {}),
            )
            .unwrap();
        let mut batch = EventBatch::default();
        batch.observe(&shared, observation.clone(), false, true);
        let before = watch.snapshot().unwrap();
        batch.reconcile(&shared, || observation);
        assert_eq!(watch.snapshot().unwrap(), before);
    }
}

#[test]
fn idle_batches_never_sample_and_session_loss_cannot_be_reconciled_as_eligible() {
    let shared = Shared::new();
    shared.observe(observed(42), false);
    let watch = shared
        .subscribe(1, Scope::DesktopWide, Arc::new(|_| {}))
        .unwrap();
    EventBatch::default().reconcile(&shared, || panic!("No idle polling"));
    let mut batch = EventBatch::default();
    batch.observe(&shared, observed(42), false, true);
    batch.observe(&shared, Observation::unavailable(), true, false);
    let before = watch.snapshot().unwrap();
    // The native caller retains active=false when sampling after a lock.
    batch.reconcile(&shared, Observation::unavailable);
    assert!(!watch.snapshot().unwrap().eligible);
    assert_eq!(watch.snapshot().unwrap(), before);
}

#[test]
fn actual_foreground_loss_is_not_hidden_by_an_eligible_notification() {
    let shared = Shared::new();
    shared.observe(observed(42), false);
    let watch = shared
        .subscribe(
            1,
            Scope::Application {
                identity: observed(42).foreground.unwrap(),
            },
            Arc::new(|_| {}),
        )
        .unwrap();
    let mut batch = EventBatch::default();
    batch.observe(&shared, observed(42), false, true);
    batch.reconcile(&shared, || observed(43));
    assert!(!watch.snapshot().unwrap().eligible);
    assert_eq!(watch.snapshot().unwrap().loss_epoch, 1);
}

#[test]
fn session_boundary_after_foreground_cancels_the_batch_completion() {
    let shared = Shared::new();
    shared.observe(observed(42), false);
    let mut batch = EventBatch::default();
    batch.observe(&shared, observed(43), false, true);
    batch.cancel_completion();
    batch.observe(&shared, Observation::unavailable(), true, false);
    assert!(batch
        .reconcile(&shared, || panic!(
            "Session fence cancels completion sampling"
        ))
        .is_none());
}
