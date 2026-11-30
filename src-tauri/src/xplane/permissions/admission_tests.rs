use super::*;
use std::{sync::mpsc, time::Duration};

fn identity() -> ProcessIdentity {
    ProcessIdentity {
        pid: 1,
        epoch: uuid::Uuid::new_v4().as_u128() as u64,
        path: format!("C:/permission-admission/{}/X-Plane.exe", uuid::Uuid::new_v4()),
    }
}

fn wait_state(game: &str, wanted: &str) -> Value {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let current = status(game);
        if current["state"] == wanted {
            return current;
        }
        assert!(Instant::now() < deadline, "expected {wanted}: {current}");
        std::thread::yield_now();
    }
}

#[test]
fn game_cancel_invalidates_a_captured_generation_and_approved_generation_is_one_shot() {
    let game = format!("approval-stale-{}", uuid::Uuid::new_v4());
    let expected = identity();
    let captured = approval_generation(&game);
    cancel(&game);
    assert!(commit_enable(&game, expected.clone(), Some(captured), Some("client".into()),
        |_, _| panic!("a stale proposal cannot start a worker")).is_err());

    let current = approval_generation(&game);
    commit_enable(&game, expected.clone(), Some(current), Some("client".into()),
        |_, _| Err("approved startup failed".into())).unwrap();
    assert_eq!(wait_state(&game, "failed")["details"], "approved startup failed");
    assert!(commit_enable(&game, expected, Some(current), Some("client".into()),
        |_, _| panic!("a replay cannot retry the worker")).is_err());
    assert_eq!(status(&game)["details"], "approved startup failed");
    cancel(&game);
}

#[test]
fn client_cancel_targets_only_its_incomplete_jobs_and_revokes_late_success() {
    let game = format!("approval-client-{}", uuid::Uuid::new_v4());
    let (release_a, waiting_a) = mpsc::sync_channel(0);
    let (release_b, waiting_b) = mpsc::sync_channel(0);
    let (entered_a, entered_a_rx) = mpsc::sync_channel(1);
    let (entered_b, entered_b_rx) = mpsc::sync_channel(1);
    let (late_monitor, late_failure) = crate::xplane::process_events::test_monitor();
    let late_failure_observer = late_failure.clone();
    let first = identity();
    let second = identity();
    let first_key = key(&first);
    let second_key = key(&second);

    let generation = approval_generation(&game);
    commit_enable(&game, first.clone(), Some(generation), Some("client-a".into()), move |_, _| {
        entered_a.send(()).unwrap();
        waiting_a.recv().unwrap();
        Ok(late_monitor)
    }).unwrap();
    entered_a_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    let generation = approval_generation(&game);
    commit_enable(&game, second.clone(), Some(generation), Some("client-b".into()), move |_, _| {
        entered_b.send(()).unwrap();
        waiting_b.recv().unwrap();
        Err("other client still active".into())
    }).unwrap();
    entered_b_rx.recv_timeout(Duration::from_secs(2)).unwrap();

    cancel_approval_client("client-a");
    assert_eq!(entries().lock().unwrap()[&first_key].state, "disabled");
    assert_eq!(entries().lock().unwrap()[&second_key].state, "starting");
    release_a.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while late_failure_observer.borrow().is_none() {
        assert!(Instant::now() < deadline, "late monitor was not revoked");
        std::thread::yield_now();
    }
    release_b.send(()).unwrap();
    assert_eq!(wait_state(&game, "failed")["details"], "other client still active");

    let ready_game = format!("approval-ready-{}", uuid::Uuid::new_v4());
    let (ready_monitor, _) = crate::xplane::process_events::test_monitor();
    let ready_identity = identity();
    let ready_key = key(&ready_identity);
    let generation = approval_generation(&ready_game);
    commit_enable(&ready_game, ready_identity, Some(generation), Some("client-a".into()),
        move |_, _| Ok(ready_monitor)).unwrap();
    wait_state(&ready_game, "ready");
    cancel_approval_client("client-a");
    assert_eq!(entries().lock().unwrap()[&ready_key].state, "ready");
    cancel(&game);
    cancel(&ready_game);
}

#[test]
fn unsupported_integration_does_not_consume_a_proposal_generation() {
    let game = "not-a-process-monitor-integration";
    let expected = identity();
    let generation = approval_generation(game);
    assert!(enable_approved(game, expected, generation, "client").is_err());
    assert_eq!(approval_generation(game), generation);
}
