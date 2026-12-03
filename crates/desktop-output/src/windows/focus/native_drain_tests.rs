use super::*;

fn target() -> Observation {
    Observation {
        foreground: Some(crate::ProcessIdentity {
            pid: 42,
            created: "123".into(),
            executable: "C:\\Fixture.exe".into(),
        }),
        error: None,
    }
}

#[test]
fn hidden_window_one_shots_drive_completion_without_a_new_foreground_event() {
    let resources = Resources::open(None).unwrap();
    INBOX.with(|slot| {
        *slot.borrow_mut() = Inbox {
            hwnd: resources.hwnd as usize,
            ..Inbox::default()
        }
    });
    let shared = Shared::new();
    shared.observe(Observation::unavailable(), false);
    let mut completion = completion::Completion::default();
    let mut active = false; // Never inspect or activate the user's foreground.
    let next = completion
        .begin(target(), Observation::unavailable(), Instant::now())
        .unwrap();
    let generation = next.unwrap().0;
    schedule(resources.hwnd, next).unwrap();
    unsafe {
        window(resources.hwnd, WM_TIMER, generation, 0);
    }
    drain(&shared, &mut active, &mut completion, resources.hwnd).unwrap();
    assert!(
        completion.accepts(generation),
        "A mismatch schedules another bounded check"
    );
    cancel(&mut completion, resources.hwnd);

    let next = completion
        .begin(Observation::unavailable(), target(), Instant::now())
        .unwrap();
    let generation = next.unwrap().0;
    schedule(resources.hwnd, next).unwrap();
    unsafe {
        window(resources.hwnd, WM_TIMER, generation, 0);
    }
    drain(&shared, &mut active, &mut completion, resources.hwnd).unwrap();
    assert!(
        !completion.accepts(generation),
        "Convergence retires the one-shot window"
    );
    INBOX.with(|slot| *slot.borrow_mut() = Inbox::default());
}

#[test]
fn session_loss_cancels_pending_native_timer_and_queued_obsolete_checks() {
    let resources = Resources::open(None).unwrap();
    INBOX.with(|slot| {
        *slot.borrow_mut() = Inbox {
            hwnd: resources.hwnd as usize,
            ..Inbox::default()
        }
    });
    let shared = Shared::new();
    shared.observe(Observation::unavailable(), false);
    let mut completion = completion::Completion::default();
    let next = completion
        .begin(target(), Observation::unavailable(), Instant::now())
        .unwrap();
    let generation = next.unwrap().0;
    schedule(resources.hwnd, next).unwrap();
    enqueue(Raw::Session(WTS_SESSION_LOCK as usize));
    enqueue(Raw::Reconcile(generation));
    let mut active = true;
    drain(&shared, &mut active, &mut completion, resources.hwnd).unwrap();
    assert!(!active && !completion.accepts(generation));
    assert!(schedule(1usize as HWND, Some((generation, 25)))
        .unwrap_err()
        .contains("timer registration"));
    INBOX.with(|slot| *slot.borrow_mut() = Inbox::default());
}
