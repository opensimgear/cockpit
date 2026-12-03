use super::super::Shared;
use super::*;
use crate::{ProcessIdentity, Scope};
use std::sync::Arc;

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
fn delayed_activation_returns_without_another_foreground_event_and_stops_checks() {
    let shared = Shared::new();
    shared.observe(observed(43), false);
    let watch = shared
        .subscribe(
            1,
            Scope::Application {
                identity: observed(42).foreground.unwrap(),
            },
            Arc::new(|_| {}),
        )
        .unwrap();
    let mut completion = Completion::default();
    let now = Instant::now();
    let (generation, delay) = completion
        .begin(observed(42), observed(43), now)
        .unwrap()
        .unwrap();
    assert_eq!(delay, 25);
    let early = completion
        .sample(generation, observed(43), now + Duration::from_millis(25))
        .unwrap();
    assert!(early.observation.is_none());
    assert_eq!(early.next, Some((generation, 50)));
    let returned = completion
        .sample(generation, observed(42), now + Duration::from_millis(100))
        .unwrap();
    shared.observe(returned.observation.unwrap(), false);
    assert!(watch.snapshot().unwrap().eligible);
    assert!(returned.next.is_none());
    assert!(!completion.accepts(generation));
    assert!(completion
        .sample(generation, observed(43), now + Duration::from_secs(1))
        .is_none());
}

#[test]
fn mismatching_samples_back_off_and_expire_in_a_bounded_window() {
    let mut completion = Completion::default();
    let now = Instant::now();
    let (generation, mut delay) = completion
        .begin(observed(42), observed(43), now)
        .unwrap()
        .unwrap();
    let mut elapsed = Duration::ZERO;
    let mut samples = 0;
    loop {
        elapsed += Duration::from_millis(u64::from(delay));
        let sample = completion
            .sample(generation, observed(43), now + elapsed)
            .unwrap();
        assert!(sample.observation.is_none());
        samples += 1;
        match sample.next {
            Some((next, wait)) => {
                assert_eq!(next, generation);
                assert!(wait <= 400);
                delay = wait;
            }
            None => break,
        }
    }
    assert_eq!(elapsed, WINDOW);
    assert!(samples <= 20);
    assert!(!completion.accepts(generation));
}

#[test]
fn newer_foreground_and_session_cancellation_reject_obsolete_timer_generations() {
    let mut completion = Completion::default();
    let now = Instant::now();
    let (old, _) = completion
        .begin(observed(42), observed(43), now)
        .unwrap()
        .unwrap();
    assert_eq!(completion.cancel(), Some(old));
    let (new, _) = completion
        .begin(observed(44), observed(43), now)
        .unwrap()
        .unwrap();
    assert_ne!(old, new);
    assert!(!completion.accepts(old));
    assert!(completion.sample(old, observed(42), now).is_none());
    assert!(completion.accepts(new));
    assert_eq!(completion.cancel(), Some(new));
    assert!(!completion.accepts(new));
    assert!(completion.sample(new, observed(44), now).is_none());
    assert!(completion.cancel().is_none());
}

#[test]
fn matching_current_state_needs_no_timer_and_changed_failed_samples_revoke() {
    let mut completion = Completion::default();
    let now = Instant::now();
    assert!(completion
        .begin(observed(42), observed(42), now)
        .unwrap()
        .is_none());
    let (generation, _) = completion
        .begin(observed(42), observed(43), now)
        .unwrap()
        .unwrap();
    let sample = completion
        .sample(
            generation,
            Observation::failed("Desktop unavailable".into()),
            now,
        )
        .unwrap();
    assert_eq!(
        sample.observation.unwrap().error.as_deref(),
        Some("Desktop unavailable")
    );
    assert!(sample.next.is_some());
    completion.generation = usize::MAX;
    assert!(completion
        .begin(observed(42), observed(43), now)
        .unwrap_err()
        .contains("exhausted"));
}
