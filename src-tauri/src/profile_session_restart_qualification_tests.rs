use super::*;

#[test]
fn interrupted_restore_and_failed_recovery_survive_multiple_reopens_without_replay() {
    let folder = temp();
    let path = folder.path().join("session.json");
    let (mut original, probe) = coordinator(Some(path.clone()));
    original.apply(candidate()).unwrap();
    let old_owner = original.status().owner.clone().unwrap();
    probe.lock().unwrap().fail = Some("restore:false".into());
    assert!(original.stop().is_err());
    assert_eq!(original.status().state, State::RecoveryNeeded);
    let durable = osg_persistence::test_support::read_evidence(&path, "recovery-profile").unwrap();
    drop(original);

    for failure in [true, false] {
        let before = probe.lock().unwrap().calls.len();
        let mut reopened = Coordinator::new(Fake(probe.clone()), Some(path.clone()));
        assert_eq!(reopened.status().state, State::RecoveryNeeded);
        assert!(reopened.status().owner.is_none());
        assert!(reopened.status().applied_snapshot.is_none());
        assert!(!reopened.validates(&old_owner));
        reopened.poll().unwrap();
        assert!(reopened.apply(candidate()).is_err());
        assert_eq!(probe.lock().unwrap().calls.len(), before, "reopen, poll and blocked apply must have no host effects");
        assert_eq!(osg_persistence::test_support::read_evidence(&path, "recovery-profile").unwrap(), durable);
        if failure { probe.lock().unwrap().fail = Some("restore:true".into()); }
        let result = reopened.recover();
        assert_eq!(result.is_err(), failure);
        let observed = probe.lock().unwrap();
        assert!(observed.owner.is_none());
        assert!(!observed.hidden);
        assert_eq!(observed.value, 42);
        assert!(observed.calls[before..].iter().all(|call| matches!(call.as_str(), "revoke" | "prepare-recovery" | "neutralize" | "restore:true")));
        drop(observed);
        if failure {
            assert_eq!(reopened.status().state, State::RecoveryNeeded);
            assert_eq!(osg_persistence::test_support::read_evidence(&path, "recovery-profile").unwrap(), durable);
        } else {
            assert_eq!(reopened.status().state, State::Stopped);
        }
        drop(reopened);
    }
    let before = probe.lock().unwrap().calls.len();
    let mut clean = Coordinator::new(Fake(probe.clone()), Some(path.clone()));
    assert_eq!(clean.status().state, State::Stopped);
    clean.poll().unwrap();
    assert_eq!(probe.lock().unwrap().calls.len(), before);
    let saved: Value = serde_json::from_slice(&osg_persistence::test_support::read_evidence(&path, "recovery-profile").unwrap()).unwrap();
    assert!(saved["active"].is_null());
    assert!(saved["pending"].is_null());
}

#[test]
fn subprocess_exit_during_profile_effect_requires_explicit_recovery() {
    const PHASE: &str = "OSG_TEST_INTERRUPT_PROFILE_PHASE";
    const INTERRUPTED: i32 = 76;
    if std::env::var_os(PHASE).is_some() {
        let journal = std::env::current_dir().unwrap().join("session.json");
        let (mut runtime, probe) = coordinator(Some(journal));
        probe.lock().unwrap().on_checkpoint = Some(|name| {
            if std::env::var(PHASE).unwrap() == name {
                // Exit before the host returns, without dropping the coordinator.
                std::process::exit(INTERRUPTED);
            }
        });
        runtime.apply(candidate()).unwrap();
        runtime.stop().unwrap();
        panic!("selected interruption point was never reached");
    }

    let test = std::thread::current().name().unwrap().to_owned();
    let phases = APPLY_PHASES.iter().map(|phase| format!("enter:{phase:?}"))
        .chain(std::iter::once("restore:false".to_owned()));
    for phase in phases {
        let dir = temp();
        let path = dir.path().join("session.json");
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &test]).current_dir(dir.path()).env(PHASE, &phase)
            .output().unwrap();
        assert_eq!(output.status.code(), Some(INTERRUPTED), "{phase}: {}", String::from_utf8_lossy(&output.stdout));
        let (mut reopened, probe) = coordinator(Some(path.clone()));
        assert_eq!(reopened.status().state, State::RecoveryNeeded, "{phase}");
        assert!(reopened.status().owner.is_none());
        assert!(reopened.status().applied_snapshot.is_none());
        reopened.poll().unwrap();
        assert!(reopened.apply(candidate()).is_err());
        assert!(probe.lock().unwrap().calls.is_empty(), "reopen replayed an effect: {phase}");
        reopened.recover().unwrap();
        assert_eq!(reopened.status().state, State::Stopped);
        let observed = probe.lock().unwrap();
        assert!(observed.calls.iter().any(|c| c == "restore:true"), "{phase}");
        assert!(observed.calls.iter().all(|c| matches!(c.as_str(), "revoke" | "prepare-recovery" | "neutralize" | "restore:true")));
        drop(observed);
        drop(reopened);
        assert_eq!(coordinator(Some(path)).0.status().state, State::Stopped);
    }
}
