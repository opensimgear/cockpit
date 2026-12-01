use super::*;
use std::sync::Arc;
use base64::{engine::general_purpose::STANDARD, Engine};

fn task(input: Value) -> Value {
    json!({"kind":"widget","source":input})
}

#[test]
fn start_queues_owned_job_and_take_marks_it_running() {
    let jobs = Jobs::default();
    let started = jobs
        .start(
            "client-a",
            task(json!({"id":"one"})),
            json!({"kind":"browser"}),
        )
        .unwrap();
    let id = started["compileId"].as_str().unwrap();
    assert_eq!(started["state"], "queued");
    let next = jobs.take_while(|| true).unwrap();
    assert_eq!(next["compileId"], id);
    assert_eq!(jobs.status("client-a", id).unwrap()["state"], "running");
    assert!(jobs.status("client-b", id).is_err());
}

#[test]
fn append_and_finish_create_owner_scoped_immutable_chunked_artifact() {
    let jobs = Jobs::default();
    let started = jobs
        .start(
            "client-a",
            task(json!({"id":"one"})),
            json!({"kind":"browser"}),
        )
        .unwrap();
    let id = started["compileId"].as_str().unwrap();
    assert!(jobs.take_while(|| true).is_some());
    let bytes = vec![37u8; 48 * 1024 + 9];
    assert!(jobs
        .append(id, 0, &STANDARD.encode(&bytes[..48 * 1024]))
        .unwrap());
    assert!(jobs
        .append(id, 48 * 1024, &STANDARD.encode(&bytes[48 * 1024..]))
        .unwrap());
    assert!(jobs
        .finish(
            id,
            json!({"resources":{"bytes":bytes.len()},"fallbacks":[]})
        )
        .unwrap());

    let status = jobs.status("client-a", id).unwrap();
    assert_eq!(status["state"], "completed");
    let artifact_id = status["result"]["artifactId"].as_str().unwrap();
    let hash = status["result"]["artifactHash"].as_str().unwrap();
    let first = jobs.read("client-a", artifact_id, hash, 0).unwrap();
    assert_eq!(first["byteLength"], bytes.len());
    assert_eq!(
        STANDARD.decode(first["base64"].as_str().unwrap()).unwrap(),
        bytes[..48 * 1024]
    );
    assert_eq!(first["nextOffset"], 48 * 1024);
    let last = jobs.read("client-a", artifact_id, hash, 48 * 1024).unwrap();
    assert_eq!(
        STANDARD.decode(last["base64"].as_str().unwrap()).unwrap(),
        bytes[48 * 1024..]
    );
    assert!(last["nextOffset"].is_null());
    assert!(jobs.read("client-b", artifact_id, hash, 0).is_err());
    assert!(jobs
        .read("client-a", artifact_id, "sha256:wrong", 0)
        .is_err());
}

#[test]
fn cancellation_prevents_late_worker_writes_and_keeps_completed_artifacts() {
    let jobs = Jobs::default();
    let queued = jobs
        .start("client-a", task(json!({"id":"queued"})), json!({}))
        .unwrap();
    let queued_id = queued["compileId"].as_str().unwrap();
    assert_eq!(
        jobs.cancel("client-a", queued_id).unwrap()["state"],
        "cancelled"
    );
    assert!(!jobs
        .append(queued_id, 0, &STANDARD.encode(b"late"))
        .unwrap());
    let next = jobs
        .start("client-a", task(json!({"id":"next"})), json!({}))
        .unwrap();
    assert_eq!(jobs.take_while(|| true).unwrap()["compileId"], next["compileId"]);

    let started = jobs
        .start("client-a", task(json!({"id":"running"})), json!({}))
        .unwrap();
    let id = started["compileId"].as_str().unwrap();
    assert!(jobs.take_while(|| true).is_some());
    jobs.append(id, 0, &STANDARD.encode(b"result")).unwrap();
    assert_eq!(jobs.cancel("client-a", id).unwrap()["state"], "cancelled");
    assert!(!jobs
        .finish(id, json!({"resources":{},"fallbacks":[]}))
        .unwrap());
    assert_eq!(jobs.status("client-a", id).unwrap()["state"], "cancelled");
}

#[test]
fn chunks_require_exact_offsets_and_owner_retirement_releases_all_records() {
    let jobs = Jobs::default();
    let started = jobs
        .start("client-a", task(json!({"id":"one"})), json!({}))
        .unwrap();
    let id = started["compileId"].as_str().unwrap();
    assert!(jobs.take_while(|| true).is_some());
    assert!(jobs.append(id, 1, &STANDARD.encode(b"bad")).is_err());
    assert!(jobs.append(id, 0, "not-base64!").is_err());
    jobs.retire_owner("client-a");
    assert!(jobs.status("client-a", id).is_err());
}

#[test]
fn shutdown_wakes_blocked_worker_and_pending_jobs_can_fail_terminally() {
    let jobs = Arc::new(Jobs::default());
    let waiting = jobs.clone();
    let worker = std::thread::spawn(move || waiting.take_while(|| true));
    jobs.shutdown();
    assert!(worker.join().unwrap().is_none());

    let jobs = Jobs::default();
    let started = jobs
        .start("client-a", task(json!({"id":"pending"})), json!({}))
        .unwrap();
    let id = started["compileId"].as_str().unwrap();
    jobs.fail_pending("compiler view unavailable");
    let status = jobs.status("client-a", id).unwrap();
    assert_eq!(status["state"], "failed");
    assert_eq!(
        status["diagnostics"][0]["message"],
        "compiler view unavailable"
    );
}

#[test]
fn stale_worker_generation_cannot_take_a_job_after_it_wakes() {
    let jobs = Jobs::default();
    let started = jobs
        .start("client-a", task(json!({"id":"one"})), json!({}))
        .unwrap();
    let id = started["compileId"].as_str().unwrap();
    assert!(jobs.take_while(|| false).is_none());
    assert_eq!(jobs.take_while(|| true).unwrap()["compileId"], id);
}

#[test]
fn fail_pending_fails_queued_and_running_work_and_releases_worker_chunks() {
    let jobs = Jobs::default();
    let running = jobs
        .start("client-a", task(json!({"id":"running"})), json!({}))
        .unwrap();
    let running_id = running["compileId"].as_str().unwrap();
    assert!(jobs.take_while(|| true).is_some());
    jobs.append(running_id, 0, &STANDARD.encode(b"partial"))
        .unwrap();
    let queued = jobs
        .start("client-b", task(json!({"id":"queued"})), json!({}))
        .unwrap();
    let queued_id = queued["compileId"].as_str().unwrap();

    jobs.fail_pending("worker unavailable");
    assert_eq!(
        jobs.status("client-a", running_id).unwrap()["state"],
        "failed"
    );
    assert_eq!(
        jobs.status("client-b", queued_id).unwrap()["state"],
        "failed"
    );
    assert!(jobs
        .finish(running_id, json!({"resources":{},"fallbacks":[]}))
        .is_err());
}
