use super::*;
use std::path::Path;

// Use a real takeover and persisted manifest. The rejected preflight consumes
// a generation without retiring the active owner, so gaps must remain valid.
fn interrupted_handoff(path: &Path) -> (RunOwner, RunOwner) {
    let (mut runtime, probe) = coordinator(Some(path.to_owned()));
    runtime.apply(candidate()).unwrap();
    runtime.apply(candidate()).unwrap();
    let outgoing = runtime.status().owner.clone().unwrap();
    probe.lock().unwrap().reject_admission = true;
    runtime.apply(candidate()).unwrap_err();
    assert!(runtime.validates(&outgoing));
    {
        let mut observed = probe.lock().unwrap();
        observed.reject_admission = false;
        observed.fail = Some("enter:Acquire".into());
        observed.next_failure = Some("restore:false".into());
    }
    let fault = runtime.apply(candidate()).unwrap_err();
    assert!(fault.contains("uncertain restore:false"), "{fault}");
    let pending = runtime.manifest.pending.as_ref().unwrap();
    let incoming = pending.incoming.as_ref().unwrap().owner.clone();
    assert_eq!(incoming.generation, outgoing.generation + 2);
    assert_eq!(pending.outgoing.as_ref().unwrap().owner, outgoing);
    (incoming, outgoing)
}

#[test]
fn contradictory_handoff_evidence_is_preserved_without_recovering_either_owner() {
    let directory = temp();
    let path = directory.path().join("session.json");
    let (incoming, outgoing) = interrupted_handoff(&path);
    let bytes = sql_read(&path).unwrap();
    let original: Value = serde_json::from_slice(&bytes).unwrap();
    for (field, replacement) in [
        ("/pending/outgoing/receipts/0/state/baseline", json!(777)),
        ("/pending/outgoing/attempted", json!([])),
        (
            "/pending/outgoing/programHash",
            json!(format!("sha256:{}", "a".repeat(64))),
        ),
        (
            "/pending/incoming/owner/generation",
            json!(outgoing.generation),
        ),
        (
            "/pending/incoming/owner/generation",
            json!(outgoing.generation - 1),
        ),
        (
            "/pending/incoming/owner/session",
            json!(uuid::Uuid::new_v4().to_string()),
        ),
    ] {
        let mut changed = original.clone();
        *changed.pointer_mut(field).unwrap() = replacement;
        let inconsistent = serde_json::to_vec(&changed).unwrap();
        sql_write(&path, &inconsistent).unwrap();
        let (mut runtime, probe) = coordinator(Some(path.clone()));
        assert_eq!(runtime.status().state, State::RecoveryNeeded);
        assert!(runtime.status().owner.is_none());
        assert!(runtime.apply(candidate()).is_err());
        let error = runtime.recover().unwrap_err();
        assert!(error.contains("Profile transition"), "{field}: {error}");
        assert_eq!(probe.lock().unwrap().calls, ["revoke"]);
        assert_eq!(sql_read(&path).unwrap(), inconsistent);
    }
    sql_write(&path, &bytes).unwrap();
    let (mut runtime, probe) = coordinator(Some(path));
    runtime.recover().unwrap();
    assert_eq!(probe.lock().unwrap().neutralized, [incoming, outgoing]);
    assert_eq!(runtime.status().state, State::Stopped);
}

#[test]
fn failed_handoff_checkpoint_keeps_both_receipts_and_defers_the_second_restore() {
    let directory = temp();
    let path = directory.path().join("session.json");
    let (incoming, outgoing) = interrupted_handoff(&path);
    let original = sql_read(&path).unwrap();
    let (mut runtime, probe) = coordinator(Some(path.clone()));
    runtime.fail_journal_saves(true);
    let error = runtime.recover().unwrap_err();
    assert!(
        error.contains("Injected profile journal failure"),
        "{error}"
    );
    assert_eq!(runtime.status().state, State::RecoveryNeeded);
    assert_eq!(sql_read(&path).unwrap(), original);
    assert_eq!(
        probe
            .lock()
            .unwrap()
            .calls
            .iter()
            .filter(|name| *name == "restore:true")
            .count(),
        1
    );
    assert!(runtime.apply(candidate()).is_err());
    drop(runtime);
    let (mut reopened, probe) = coordinator(Some(path));
    reopened.recover().unwrap();
    assert_eq!(probe.lock().unwrap().neutralized, [incoming, outgoing]);
    assert_eq!(reopened.status().state, State::Stopped);
}

#[test]
fn exit_during_second_restore_never_replays_the_retired_incoming_owner() {
    const CHILD: &str = "OSG_TEST_INTERRUPT_SECOND_PROFILE_RESTORE";
    const INTERRUPTED: i32 = 77;
    if std::env::var_os(CHILD).is_some() {
        let path = std::env::current_dir().unwrap().join("session.json");
        let (mut runtime, probe) = coordinator(Some(path));
        probe.lock().unwrap().on_checkpoint = Some(|name| {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static RESTORES: AtomicUsize = AtomicUsize::new(0);
            if name == "restore:true" && RESTORES.fetch_add(1, Ordering::SeqCst) == 1 {
                std::process::exit(INTERRUPTED);
            }
        });
        runtime.recover().unwrap();
        panic!("Second restore was never reached");
    }

    let directory = temp();
    let path = directory.path().join("session.json");
    let (incoming, outgoing) = interrupted_handoff(&path);
    let test = std::thread::current().name().unwrap().to_owned();
    let child = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &test])
        .current_dir(directory.path())
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert_eq!(
        child.status.code(),
        Some(INTERRUPTED),
        "{}",
        String::from_utf8_lossy(&child.stdout)
    );
    let saved: Value = serde_json::from_slice(&sql_read(&path).unwrap()).unwrap();
    assert_eq!(saved["pending"]["incoming"], Value::Null);
    assert_eq!(saved["pending"]["outgoing"], saved["active"]);
    assert_eq!(saved["active"]["owner"], json!(outgoing));
    let (mut reopened, probe) = coordinator(Some(path.clone()));
    assert_eq!(reopened.status().state, State::RecoveryNeeded);
    assert!(reopened.status().owner.is_none());
    assert!(!reopened.validates(&outgoing));
    assert!(!reopened.validates(&incoming));
    reopened.poll().unwrap();
    assert!(reopened.apply(candidate()).is_err());
    assert!(probe.lock().unwrap().calls.is_empty());
    reopened.recover().unwrap();
    assert_eq!(reopened.status().state, State::Stopped);
    let observed = probe.lock().unwrap();
    assert_eq!(observed.neutralized, [outgoing]);
    assert_eq!(
        observed.calls,
        ["revoke", "prepare-recovery", "neutralize", "restore:true"]
    );
    assert!(!observed.hidden);
    assert_eq!(observed.value, 42);
    drop(observed);
    drop(reopened);
    assert_eq!(coordinator(Some(path)).0.status().state, State::Stopped);
}
