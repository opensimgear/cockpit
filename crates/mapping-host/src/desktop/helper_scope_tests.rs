use super::*;
use crate::desktop::tests::{frame, prepared_fixture};
use osg_mapping::{desktop::{Action, Key}, engine::Reason};
use std::sync::atomic::Ordering;

#[test]
fn ineligible_helper_reports_paused_while_fresh_neutral_can_probe_a_return() {
    let (mut desktop, mut phase, eligible, events) = prepared_fixture(Action::KeyHold { key: Key(4) }, false);
    eligible.store(false, Ordering::Release);
    desktop.start_focused(&phase, true).unwrap();
    let admission = desktop.output.child_scope().unwrap().admission;
    for sequence in 2..5 {
        let held = frame(&mut phase, sequence, sequence, Reason::Change, true);
        desktop.poll_focused(&held, &phase, true).unwrap();
        assert_eq!(desktop.readiness(), Readiness::Paused);
        let status = desktop.status();
        assert_eq!(status["state"], "paused");
        assert_eq!(status["scopeError"], "Foreground scope is not eligible for keyboard and mouse output.");
        assert_eq!(desktop.output.child_scope().unwrap().admission, admission);
        assert!(events.lock().unwrap().is_empty());
    }
    // Eligible=false is a cached receipt, not authority to block a fresh
    // neutral Arm from checking the current native foreground on return.
    eligible.store(true, Ordering::Release);
    let neutral = frame(&mut phase, 5, 5, Reason::Change, false);
    desktop.poll_focused(&neutral, &phase, true).unwrap();
    assert!(desktop.output.child_scope().unwrap().eligible);
    assert_eq!(desktop.status()["scopeError"], Value::Null);
    assert_eq!(desktop.readiness(), Readiness::Active);
    assert!(events.lock().unwrap().is_empty());
    let press = frame(&mut phase, 6, 6, Reason::Change, true);
    desktop.poll_focused(&press, &phase, true).unwrap();
    assert_eq!(events.lock().unwrap().len(), 1);
    desktop.stop().unwrap();
    assert_eq!(desktop.readiness(), Readiness::Stopped);
    assert_eq!(desktop.status()["scopeError"], Value::Null);
}

#[test]
fn missing_receipt_stays_faulted_until_a_fresh_desktop_is_constructed() {
    let (mut desktop, phase, _, events) = prepared_fixture(Action::KeyHold { key: Key(4) }, false);
    desktop.started = true;
    for _ in 0..2 {
        assert!(desktop.poll_focused(&[], &phase, true).unwrap_err().contains("receipt is missing"));
        assert_eq!(desktop.readiness(), Readiness::Faulted);
        assert!(desktop.status()["scopeError"].is_null());
        assert!(events.lock().unwrap().is_empty());
    }
    desktop.stop().unwrap();
    let (mut replacement, phase, _, events) = prepared_fixture(Action::KeyHold { key: Key(4) }, false);
    replacement.start_focused(&phase, true).unwrap();
    assert_eq!(replacement.readiness(), Readiness::Active);
    assert!(replacement.status()["scopeError"].is_null());
    assert!(events.lock().unwrap().is_empty());
}
