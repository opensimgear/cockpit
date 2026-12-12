use super::*;

fn process(pid: u32, created: &str) -> ProcessIdentity {
    ProcessIdentity { executable: "C:\\Fixture\\Game.exe".into(), pid, created: created.into() }
}

fn bind(pin: &mut ProcessPin, process: ProcessIdentity) -> Scope {
    let scope = pin.observed(Some(process)).unwrap();
    pin.bound(Some(&scope));
    scope
}

#[test]
fn initial_external_process_can_bind_after_waiting_and_keeps_its_exact_identity() {
    let mut pin = ProcessPin::default();
    assert_eq!(pin.observed(None), None);
    pin.bound(None);
    let first = process(42, "10");
    let scope = bind(&mut pin, first.clone());
    assert_eq!(pin.observed(Some(first.clone())), Some(scope.clone()));
    // Focus changes and temporarily unavailable process observations do not
    // replace or retire the pin; only fresh process facts reach observed().
    pin.bound(None);
    assert_eq!(pin.observed(Some(first)), Some(scope));
}

#[test]
fn exited_process_cannot_rebind_after_external_restart_under_the_same_run() {
    let mut pin = ProcessPin::default();
    let first = process(42, "10");
    bind(&mut pin, first.clone());
    assert_eq!(pin.observed(None), None);
    assert_eq!(pin.observed(Some(process(43, "11"))), None);
    assert_eq!(pin.observed(Some(first)), None, "A retired run never rearms");
    pin.bound(Some(&Scope::Application { identity: process(43, "11") }));
    assert!(matches!(pin, ProcessPin::Retired));
}

#[test]
fn replacement_without_an_absence_observation_and_pid_reuse_both_retire_the_run() {
    for replacement in [process(43, "11"), process(42, "11"), ProcessIdentity {
        executable: "C:\\Other\\Game.exe".into(), ..process(42, "10")
    }] {
        let mut pin = ProcessPin::default();
        bind(&mut pin, process(42, "10"));
        assert_eq!(pin.observed(Some(replacement)), None);
        assert!(matches!(pin, ProcessPin::Retired));
    }
}

#[test]
fn new_activation_can_bind_the_replacement_and_non_application_scope_does_not_pin() {
    let mut previous = ProcessPin::default();
    bind(&mut previous, process(42, "10"));
    let replacement = process(43, "11");
    assert_eq!(previous.observed(Some(replacement.clone())), None);
    let mut activation = ProcessPin::default();
    activation.bound(Some(&Scope::DesktopWide));
    assert!(matches!(activation, ProcessPin::Unbound));
    assert_eq!(bind(&mut activation, replacement.clone()), Scope::Application { identity: replacement });
}

#[test]
fn an_unsuccessful_bind_does_not_capture_authority() {
    let mut pin = ProcessPin::default();
    assert!(pin.observed(Some(process(42, "10"))).is_some());
    assert!(matches!(pin, ProcessPin::Unbound));
    assert_eq!(bind(&mut pin, process(43, "11")), Scope::Application { identity: process(43, "11") });
}
