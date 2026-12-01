use super::*;
use tempfile::TempDir;

fn anchor(root: &TempDir) -> std::path::PathBuf {
    root.path().join("config.json")
}

fn package() -> Value {
    json!({"id":"vjoy", "sha256":"abc123"})
}

fn reopened(root: &TempDir, boot: &str) -> InstallerJobs {
    InstallerJobs::open_with_boot(&anchor(root), boot.into()).unwrap()
}

fn simulate_launcher_exit(store: &InstallerJobs) {
    let (revision, record) = store.database.read_with_revision(DOMAIN, KEY).unwrap();
    let mut ledger: Ledger = serde_json::from_slice(&record.unwrap().payload).unwrap();
    for job in &mut ledger.jobs {
        job.owner_pid = Some(u32::MAX - 1);
        job.owner_process = Some("stale-process".into());
    }
    let payload = serde_json::to_vec(&ledger).unwrap();
    store
        .database
        .commit(&[Change {
            domain: DOMAIN,
            key: KEY,
            expected_revision: revision,
            payload: Some(&payload),
        }])
        .unwrap();
}

#[test]
fn reservations_and_replays_survive_reopening_the_sqlite_store() {
    let root = TempDir::new().unwrap();
    let store = reopened(&root, "boot-a");
    let (reserved, is_new) = store
        .reserve("job-1", Some(("client", "operation", "sig")), &package())
        .unwrap();
    assert!(is_new);
    assert_eq!(reserved["phase"], "preflight");
    store
        .advance(
            "job-1",
            JobPhase::AwaitingConsent,
            None,
            "Waiting for consent.",
        )
        .unwrap();
    simulate_launcher_exit(&store);
    drop(store);

    let reopened = reopened(&root, "boot-a");
    let replay = reopened
        .replay("client", "operation", "sig")
        .unwrap()
        .unwrap();
    assert_eq!(replay["jobId"], "job-1");
    assert_eq!(replay["phase"], "uncertain");
    assert!(reopened.busy());
}

#[test]
fn boot_change_releases_only_the_ambiguous_installer_blocker() {
    let root = TempDir::new().unwrap();
    let store = reopened(&root, "boot-a");
    store.reserve("job-1", None, &package()).unwrap();
    store
        .advance("job-1", JobPhase::AwaitingConsent, None, "Consent pending.")
        .unwrap();
    simulate_launcher_exit(&store);
    drop(store);

    let after_reboot = reopened(&root, "boot-b");
    assert!(!after_reboot.busy());
    assert_eq!(after_reboot.read("job-1").unwrap()["phase"], "uncertain");
}

#[test]
fn preflight_recovery_is_failed_and_does_not_block_a_retry() {
    let root = TempDir::new().unwrap();
    let store = reopened(&root, "boot-a");
    store.reserve("job-1", None, &package()).unwrap();
    simulate_launcher_exit(&store);
    drop(store);

    let recovered = reopened(&root, "boot-a");
    assert_eq!(recovered.read("job-1").unwrap()["phase"], "failed");
    assert!(!recovered.busy());
}

#[test]
fn job_and_operation_id_conflicts_are_rejected_without_overwriting_receipts() {
    let root = TempDir::new().unwrap();
    let store = reopened(&root, "boot-a");
    store
        .reserve("job-1", Some(("client", "operation", "sig")), &package())
        .unwrap();
    assert!(store.reserve("job-1", None, &package()).is_err());
    assert!(store
        .reserve(
            "job-2",
            Some(("client", "operation", "different")),
            &package()
        )
        .is_err());
    assert!(store
        .reserve("job-3", Some(("client", "other", "sig")), &package())
        .is_err());
    assert_eq!(store.read("job-1").unwrap()["phase"], "preflight");
}

#[test]
fn concurrent_reservations_for_one_operation_create_only_one_job() {
    use std::sync::{Arc, Barrier};
    use std::thread;

    let root = TempDir::new().unwrap();
    let first = Arc::new(reopened(&root, "boot-a"));
    let second = Arc::new(reopened(&root, "boot-a"));
    let gate = Arc::new(Barrier::new(2));
    let launch = |store: Arc<InstallerJobs>, gate: Arc<Barrier>, job_id: &'static str| {
        thread::spawn(move || {
            gate.wait();
            store
                .reserve(
                    job_id,
                    Some(("client", "operation", "sig")),
                    &package(),
                )
                .unwrap()
        })
    };
    let a = launch(first, gate.clone(), "job-a");
    let b = launch(second, gate, "job-b");
    let a = a.join().unwrap();
    let b = b.join().unwrap();
    assert_ne!(a.1, b.1);
    assert_eq!(a.0["jobId"], b.0["jobId"]);
}

#[test]
fn phase_changes_are_checked_and_completed_receipts_remain_replayable() {
    let root = TempDir::new().unwrap();
    let store = reopened(&root, "boot-a");
    store
        .reserve("job-1", Some(("client", "operation", "sig")), &package())
        .unwrap();
    assert!(store
        .advance("job-1", JobPhase::Completed, Some(0), "Done.")
        .is_err());
    store
        .advance("job-1", JobPhase::AwaitingConsent, None, "Consent.")
        .unwrap();
    store
        .advance("job-1", JobPhase::Installing, None, "Running.")
        .unwrap();
    let receipt = store
        .advance("job-1", JobPhase::Completed, Some(0), "Done.")
        .unwrap();
    assert_eq!(receipt["phase"], "completed");
    assert!(!store.busy());
    assert_eq!(
        store.replay("client", "operation", "sig").unwrap().unwrap(),
        receipt
    );
}
