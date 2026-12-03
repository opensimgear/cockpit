use super::*;

fn cancel(completion: &mut completion::Completion, hwnd: HWND) {
    if let Some(generation) = completion.cancel() {
        unsafe {
            KillTimer(hwnd, generation);
        }
    }
}
fn schedule(hwnd: HWND, next: Option<(usize, u32)>) -> Result<(), String> {
    if let Some((generation, delay)) = next {
        if unsafe { SetTimer(hwnd, generation, delay, None) } == 0 {
            return Err(failure("completion timer registration"));
        }
    }
    Ok(())
}
pub(super) fn drain(
    shared: &Shared,
    active: &mut bool,
    completion: &mut completion::Completion,
    hwnd: HWND,
) -> Result<(), String> {
    let mut batch = reconcile::EventBatch::default();
    loop {
        let raw = INBOX.with(|slot| {
            let mut inbox = slot.borrow_mut();
            if let Some(error) = &inbox.failure {
                return Err(error.clone());
            }
            Ok(inbox.queue.pop_front())
        })?;
        let Some(raw) = raw else {
            if let Some((target, current)) = batch.reconcile(shared, || {
                inspect(unsafe { GetForegroundWindow() }, *active)
            }) {
                schedule(hwnd, completion.begin(target, current, Instant::now())?)?;
            }
            return Ok(());
        };
        match raw {
            Raw::Foreground(target) => {
                cancel(completion, hwnd);
                batch.observe(shared, inspect(target as HWND, *active), false, true);
            }
            Raw::DesktopSwitch => {
                cancel(completion, hwnd);
                batch.cancel_completion();
                batch.observe(shared, fresh(active), true, false);
            }
            Raw::Session(reason) => {
                cancel(completion, hwnd);
                batch.cancel_completion();
                match reason as u32 {
                    WTS_SESSION_LOCK
                    | WTS_SESSION_LOGOFF
                    | WTS_CONSOLE_DISCONNECT
                    | WTS_REMOTE_DISCONNECT => {
                        *active = false;
                        batch.observe(shared, Observation::unavailable(), true, false);
                    }
                    WTS_SESSION_UNLOCK
                    | WTS_SESSION_LOGON
                    | WTS_CONSOLE_CONNECT
                    | WTS_REMOTE_CONNECT
                    | WTS_SESSION_DESKTOP_READY => {
                        batch.observe(shared, fresh(active), false, false)
                    }
                    _ => {}
                }
            }
            Raw::Reconcile(generation) => {
                if completion.accepts(generation) {
                    let current = inspect(unsafe { GetForegroundWindow() }, *active);
                    if let Some(sample) = completion.sample(generation, current, Instant::now()) {
                        if let Some(observation) = sample.observation {
                            shared.observe(observation, false);
                        }
                        schedule(hwnd, sample.next)?;
                    }
                }
            }
        }
        if shared.terminal().is_some() || shared.closing() {
            return Ok(());
        }
    }
}

#[cfg(test)]
#[path = "native_drain_tests.rs"]
mod tests;
