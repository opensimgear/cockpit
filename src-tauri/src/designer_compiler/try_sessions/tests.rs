use super::*;

#[test]
fn large_try_results_preserve_bounded_replay_and_flag_dropped_details() {
    let trace = vec![json!({"event":"x".repeat(256)}); 256];
    let bounded = super::queue::bounded_result(json!({"nowMs":100,"trace":trace,
        "requestedOutputs":[{"value":true}],"regions":[{"state":"active"}]}))
    .unwrap();
    assert_eq!(bounded["traceTruncated"], true);
    assert!(bounded["trace"].as_array().unwrap().len() < 256);
    assert_eq!(bounded["requestedOutputs"], json!([{"value":true}]));
    assert_eq!(bounded["regions"], json!([{"state":"active"}]));
    assert!(encoded_len(&bounded).unwrap() <= 46 * 1024);
    assert!(super::queue::bounded_result(json!({"unbounded":"x".repeat(48 * 1024)})).is_err());
}
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

fn begin(sessions: &Arc<TrySessions>, owner: &'static str) -> Value {
    let waiting = sessions.clone();
    let caller = thread::spawn(move || {
        waiting.begin(
            owner,
            Arc::new(json!({"widgets":[{"id":"radio"}]})),
            Some("main"),
            || Ok(()),
        )
    });
    let task = sessions.take_while(|| true).unwrap();
    assert_eq!(task["kind"], "begin");
    assert_eq!(task["pageId"], "main");
    assert_eq!(task["artifact"]["widgets"][0]["id"], "radio");
    sessions
        .finish(
            task["taskId"].as_str().unwrap(),
            json!({"counter":0}),
            json!({"values":[]}),
        )
        .unwrap();
    caller.join().unwrap().unwrap()
}

#[test]
fn begin_step_are_serialized_and_worker_receives_exact_snapshot_and_artifact() {
    let sessions = Arc::new(TrySessions::default());
    let started = begin(&sessions, "client-a");
    assert_eq!(started["state"], "ready");
    assert_eq!(started["sequence"], 0);
    let id = started["tryId"].as_str().unwrap().to_owned();

    let waiting = sessions.clone();
    let step = thread::spawn(move || {
        waiting.step(
            "client-a",
            &id,
            0,
            json!([{"type":"press","control":"radio"}]),
            250,
            || Ok(()),
        )
    });
    let task = sessions.take_while(|| true).unwrap();
    assert_eq!(task["kind"], "step");
    assert_eq!(task["snapshot"], json!({"counter":0}));
    assert_eq!(task["events"][0]["control"], "radio");
    assert_eq!(task["advanceMs"], 250);
    assert_eq!(task["artifact"]["widgets"][0]["id"], "radio");
    assert!(task.get("pageId").is_none());
    sessions
        .finish(
            task["taskId"].as_str().unwrap(),
            json!({"counter":1}),
            json!({"values":[1]}),
        )
        .unwrap();
    let result = step.join().unwrap().unwrap();
    assert_eq!(result["sequence"], 1);
    assert_eq!(result["values"], json!([1]));
    assert!(result.get("snapshot").is_none());
}

#[test]
fn stale_sequence_wrong_owner_and_concurrent_step_are_rejected() {
    let sessions = Arc::new(TrySessions::default());
    let started = begin(&sessions, "client-a");
    let id = started["tryId"].as_str().unwrap().to_owned();
    assert!(sessions
        .step("client-b", &id, 0, json!([]), 0, || Ok(()))
        .is_err());
    assert!(sessions
        .step("client-a", &id, 1, json!([]), 0, || Ok(()))
        .is_err());

    let waiting = sessions.clone();
    let step_id = id.clone();
    let step =
        thread::spawn(move || waiting.step("client-a", &step_id, 0, json!([]), 0, || Ok(())));
    let task = sessions.take_while(|| true).unwrap();
    assert!(sessions
        .step("client-a", &id, 0, json!([]), 0, || Ok(()))
        .is_err());
    assert!(sessions
        .finish(
            task["taskId"].as_str().unwrap(),
            json!({"counter":1}),
            json!({})
        )
        .unwrap());
    assert_eq!(step.join().unwrap().unwrap()["sequence"], 1);
}

#[test]
fn failed_step_preserves_snapshot_and_cumulative_clock_is_bounded() {
    let sessions = Arc::new(TrySessions::default());
    let started = begin(&sessions, "client-a");
    let id = started["tryId"].as_str().unwrap().to_owned();
    let waiting = sessions.clone();
    let step_id = id.clone();
    let step =
        thread::spawn(move || waiting.step("client-a", &step_id, 0, json!([]), 9_000, || Ok(())));
    let task = sessions.take_while(|| true).unwrap();
    sessions
        .fail(task["taskId"].as_str().unwrap(), "preview failed")
        .unwrap();
    assert_eq!(step.join().unwrap().unwrap_err(), "preview failed");

    let waiting = sessions.clone();
    let step_id = id.clone();
    let step =
        thread::spawn(move || waiting.step("client-a", &step_id, 0, json!([]), 9_000, || Ok(())));
    let task = sessions.take_while(|| true).unwrap();
    assert_eq!(task["snapshot"], json!({"counter":0}));
    sessions
        .finish(
            task["taskId"].as_str().unwrap(),
            json!({"counter":1}),
            json!({}),
        )
        .unwrap();
    step.join().unwrap().unwrap();
    assert!(sessions
        .step("client-a", &id, 1, json!([]), 1_001, || Ok(()))
        .is_err());
}

#[test]
fn end_cancels_pending_work_and_is_owner_scoped_idempotent() {
    let sessions = Arc::new(TrySessions::default());
    let started = begin(&sessions, "client-a");
    let id = started["tryId"].as_str().unwrap().to_owned();
    let waiting = sessions.clone();
    let step_id = id.clone();
    let step =
        thread::spawn(move || waiting.step("client-a", &step_id, 0, json!([]), 0, || Ok(())));
    let task = sessions.take_while(|| true).unwrap();
    assert!(sessions.end("client-b", &id).is_err());
    assert_eq!(sessions.end("client-a", &id).unwrap()["state"], "ended");
    assert_eq!(
        sessions.end("client-a", &id).unwrap()["state"],
        "already-ended"
    );
    assert!(
        sessions
            .finish(task["taskId"].as_str().unwrap(), json!({}), json!({}))
            .unwrap()
            == false
    );
    assert!(step.join().unwrap().is_err());
}

#[test]
fn end_releases_capacity_and_keeps_only_a_bounded_owner_tombstone() {
    let sessions = Arc::new(TrySessions::default());
    let started = begin(&sessions, "client-a");
    let id = started["tryId"].as_str().unwrap().to_owned();
    assert_eq!(sessions.end("client-a", &id).unwrap()["state"], "ended");
    {
        let inner = sessions.lock();
        assert!(inner.sessions.is_empty());
        assert_eq!(inner.retained_artifact_bytes, 0);
    }
    let another = begin(&sessions, "client-a");
    assert_ne!(another["tryId"], id);
    assert_eq!(
        sessions.end("client-a", &id).unwrap()["state"],
        "already-ended"
    );

    for _ in 0..MAX_TOMBSTONES {
        let created = begin(&sessions, "client-b");
        sessions
            .end("client-b", created["tryId"].as_str().unwrap())
            .unwrap();
    }
    assert!(sessions.end("client-a", &id).is_err());
    assert!(sessions.lock().tombstones.len() <= MAX_TOMBSTONES);
}

#[test]
fn shutdown_wakes_queue_waiter_and_retirement_cancels_owner_waiter() {
    let sessions = Arc::new(TrySessions::default());
    let keep_running = Arc::new(AtomicBool::new(true));
    let waiting = sessions.clone();
    let active = keep_running.clone();
    let worker = thread::spawn(move || waiting.take_while(|| active.load(Ordering::Acquire)));
    sessions.shutdown();
    assert!(worker.join().unwrap().is_none());

    let sessions = Arc::new(TrySessions::default());
    let waiting = sessions.clone();
    let begin =
        thread::spawn(move || waiting.begin("client-a", Arc::new(json!({})), None, || Ok(())));
    let task = sessions.take_while(|| true).unwrap();
    sessions.retire_owner("client-a");
    assert!(begin.join().unwrap().is_err());
    assert!(!sessions
        .finish(task["taskId"].as_str().unwrap(), json!({}), json!({}))
        .unwrap());
}

#[test]
fn admission_guard_is_dropped_before_waiting_for_worker_completion() {
    struct DropFlag(std::sync::mpsc::Sender<()>);
    impl Drop for DropFlag {
        fn drop(&mut self) {
            let _ = self.0.send(());
        }
    }
    let sessions = Arc::new(TrySessions::default());
    let (dropped, released) = std::sync::mpsc::channel();
    let waiting = sessions.clone();
    let caller = thread::spawn(move || {
        waiting.begin("client-a", Arc::new(json!({})), None, || Ok(DropFlag(dropped)))
    });
    let task = sessions.take_while(|| true).unwrap();
    // Taking the queued task can win the race with admission's drop. Wait for
    // that drop while withholding completion, proving it cannot depend on the
    // worker finishing rather than on a particular scheduling interleaving.
    released.recv_timeout(Duration::from_secs(2)).expect("Admission must be released before worker completion");
    sessions
        .finish(task["taskId"].as_str().unwrap(), json!({}), json!({}))
        .unwrap();
    assert!(caller.join().unwrap().is_ok());
}
