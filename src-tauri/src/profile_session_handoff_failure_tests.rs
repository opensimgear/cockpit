use super::*;

#[test]
fn compensation_after_a_later_activation_failure_does_not_authorize_recovery() {
    let (mut runtime, probe) = coordinator(None);
    let baseline = probe.lock().unwrap().value;
    runtime.apply(candidate()).unwrap();
    let outgoing = runtime.status().owner.clone().unwrap();
    {
        let mut host = probe.lock().unwrap();
        assert_ne!(host.value, baseline);
        host.fail = Some("enter:Acquire".into());
        host.on_checkpoint = Some(|operation| {
            assert_ne!(
                operation, "restore:true",
                "only explicit recovery may authorize cleanup"
            );
            assert_ne!(
                operation, "authorize",
                "failed activation must not start a worker"
            );
        });
    }

    let fault = runtime.apply(candidate()).unwrap_err();
    assert!(fault.contains("uncertain enter:Acquire"), "{fault}");
    assert_eq!(runtime.status().state, State::RecoveryNeeded);
    assert!(!runtime.validates(&outgoing));
    assert!(runtime.apply(candidate()).is_err());
    let host = probe.lock().unwrap();
    assert_eq!(host.value, baseline);
    assert!(host.owner.is_none());
    assert!(!host.hidden);
}

// A failed stop may consume the outgoing worker handle. Retrying that stop
// during takeover could hide the failure and lose the need for recovery.
fn assert_retirement_order(host: &Probe, outgoing: &RunOwner, incoming_revision: u64) -> RunOwner {
    assert!(host.owner.is_none(), "retirement must revoke authority");
    let [retired, prepared] = host.neutralized.as_slice() else {
        panic!("stop the outgoing and prepared runs once each");
    };
    assert_eq!(retired, outgoing);
    assert_eq!(prepared.profile_revision, incoming_revision);
    prepared.clone()
}

#[test]
fn failed_retirement_preserves_both_owners_until_explicit_recovery_after_restart() {
    for (failure, simultaneous) in [("revoke", false), ("neutralize", false), ("revoke", true)] {
        let folder = temp();
        let path = folder.path().join("session.json");
        let (mut runtime, probe) = coordinator(Some(path.clone()));
        let baseline = probe.lock().unwrap().value;
        runtime.apply(candidate()).unwrap();
        let outgoing = runtime.status().owner.clone().unwrap();
        let mut replacement = candidate();
        replacement.document.revision += 1;
        let incoming_revision = replacement.document.revision;
        let active_value = {
            let mut host = probe.lock().unwrap();
            host.fail = Some(failure.into());
            host.next_failure = simultaneous.then(|| "neutralize".into());
            host.on_checkpoint = Some(|operation| {
                assert!(
                    !operation.starts_with("restore:"),
                    "wait for explicit recovery"
                );
                assert!(
                    !operation.starts_with("enter:"),
                    "do not apply the replacement"
                );
                assert_ne!(operation, "authorize", "do not start the replacement");
            });
            host.value
        };

        let fault = runtime.apply(replacement).unwrap_err();
        assert!(fault.contains(&format!("uncertain {failure}")), "{fault}");
        if simultaneous {
            assert!(fault.contains("uncertain neutralize"), "{fault}");
        }
        assert_eq!(runtime.status().state, State::RecoveryNeeded);
        assert!(!runtime.validates(&outgoing));
        let incoming =
            assert_retirement_order(&probe.lock().unwrap(), &outgoing, incoming_revision);
        assert!(!runtime.validates(&incoming));
        assert!(runtime.stop().is_err());
        assert!(runtime.apply(candidate()).is_err());
        drop(runtime);

        let mut restarted = Coordinator::new(Fake(probe.clone()), Some(path.clone()));
        assert_eq!(restarted.status().state, State::RecoveryNeeded);
        assert!(restarted.apply(candidate()).is_err());
        {
            let mut host = probe.lock().unwrap();
            assert!(host.owner.is_none());
            assert!(!host.hidden);
            assert_eq!(host.value, active_value);
            host.on_checkpoint = None;
            host.neutralized.clear();
        }
        restarted.recover().unwrap();
        assert_eq!(restarted.status().state, State::Stopped);
        {
            let host = probe.lock().unwrap();
            assert!(host.neutralized.contains(&outgoing));
            assert!(host.neutralized.contains(&incoming));
            assert_eq!(host.value, baseline);
            assert!(host.owner.is_none());
            assert!(!host.hidden);
        }
        drop(restarted);

        let (mut ready, host) = coordinator(Some(path));
        assert_eq!(ready.status().state, State::Stopped);
        ready.apply(candidate()).unwrap();
        let owner = ready.status().owner.clone().unwrap();
        assert!(ready.validates(&owner));
        assert_eq!(host.lock().unwrap().owner.as_ref(), Some(&owner));
        ready.stop().unwrap();
        assert_eq!(host.lock().unwrap().value, baseline);
        assert!(!ready.validates(&owner));
    }
}

#[test]
fn stop_and_recover_report_both_authority_or_preparation_and_neutralization_failures() {
    for (recover, failure) in [
        (false, "revoke"),
        (true, "revoke"),
        (true, "prepare-recovery"),
    ] {
        let (mut runtime, probe) = coordinator(None);
        let baseline = probe.lock().unwrap().value;
        runtime.apply(candidate()).unwrap();
        let owner = runtime.status().owner.clone().unwrap();
        let active_value = {
            let mut host = probe.lock().unwrap();
            host.fail = Some(failure.into());
            host.next_failure = Some("neutralize".into());
            host.value
        };
        let result = if recover {
            runtime.recover()
        } else {
            runtime.stop()
        };
        let error = result.unwrap_err();
        assert!(error.contains(&format!("uncertain {failure}")), "{error}");
        assert!(error.contains("uncertain neutralize"), "{error}");
        assert_eq!(runtime.status().fault.as_ref(), Some(&error));
        assert_eq!(runtime.status().state, State::RecoveryNeeded);
        assert!(!runtime.validates(&owner));
        assert!(runtime.guard_request("action_invoke").is_err());
        {
            let host = probe.lock().unwrap();
            assert!(host.owner.is_none());
            assert!(!host.hidden);
            assert_eq!(host.value, active_value);
        }

        runtime.recover().unwrap();
        assert_eq!(runtime.status().state, State::Stopped);
        assert!(runtime.status().fault.is_none());
        assert!(runtime.guard_request("action_invoke").is_ok());
        let host = probe.lock().unwrap();
        assert_eq!(host.value, baseline);
        assert!(host.owner.is_none());
        assert!(!host.hidden);
    }
}
