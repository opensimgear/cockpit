use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
};

pub(crate) mod windows;

static SETUP: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum InstallPhase {
    Completed,
    Cancelled,
    Failed,
    RestartRequired,
    Uncertain,
}

impl InstallPhase {
    fn from_exit_code(code: Option<i32>) -> Self {
        match code {
            Some(0) => Self::Completed,
            Some(3010 | 1641) => Self::RestartRequired,
            Some(1602 | 1223) => Self::Cancelled,
            Some(_) => Self::Failed,
            None => Self::Uncertain,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct InstallOutcome {
    pub(crate) phase: InstallPhase,
    pub(crate) exit_code: Option<i32>,
    pub(crate) message: String,
}

impl InstallOutcome {
    fn from_exit_code(exit_code: Option<i32>) -> Self {
        let phase = InstallPhase::from_exit_code(exit_code);
        let message = match phase {
            InstallPhase::Completed => "Setup finished. Complete any Windows restart requested by the installer, then inspect the dependency in Cockpit. Installation does not enable mapping or visibility controls.".into(),
            InstallPhase::Cancelled => "Setup was cancelled. You can run it again when ready.".into(),
            InstallPhase::Failed => format!(
                "Setup did not complete (exit code {}). Review the installer and retry if needed.",
                exit_code.expect("failed phase has an exit code")
            ),
            InstallPhase::RestartRequired => "Setup requires a Windows restart. Restart Windows before inspecting the dependency in Cockpit.".into(),
            InstallPhase::Uncertain => "Setup ended without a confirmed exit code.".into(),
        };
        Self {
            phase,
            exit_code,
            message,
        }
    }

    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Self {
            phase: InstallPhase::Failed,
            exit_code: None,
            message: message.into(),
        }
    }
}

pub(crate) fn lock_setup() -> Result<MutexGuard<'static, ()>, String> {
    SETUP
        .try_lock()
        .map_err(|_| "Another dependency setup operation is already running.".into())
}

pub(super) fn run_tracked<P, V, R, B, I, L>(
    path: &Path,
    verify_signature: V,
    prepare: R,
    before_consent: B,
    installing: I,
    launch: L,
) -> InstallOutcome
where
    V: FnOnce(&Path) -> Result<(), String>,
    R: FnOnce(&Path) -> Result<P, String>,
    B: FnOnce() -> Result<(), String>,
    I: FnOnce(),
    L: FnOnce(P, B, I) -> InstallOutcome,
{
    if let Err(message) = verify_signature(path) {
        return InstallOutcome::failed(message);
    }
    let prepared = match prepare(path) {
        Ok(prepared) => prepared,
        Err(message) => return InstallOutcome::failed(message),
    };
    launch(prepared, before_consent, installing)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    fn run_fixture(
        launch_result: Result<Option<i32>, String>,
    ) -> (InstallOutcome, Vec<&'static str>) {
        let events = Rc::new(RefCell::new(Vec::new()));
        let verified = Rc::clone(&events);
        let prepared = Rc::clone(&events);
        let consent = Rc::clone(&events);
        let installing = Rc::clone(&events);
        let outcome = run_tracked(
            Path::new("fixture-installer.exe"),
            move |_| {
                verified.borrow_mut().push("verified");
                Ok(())
            },
            move |_| {
                prepared.borrow_mut().push("prepared");
                Ok(())
            },
            move || {
                consent.borrow_mut().push("consent");
                Ok(())
            },
            move || installing.borrow_mut().push("installing"),
            move |(), before, child_started| {
                if let Err(message) = before() {
                    return InstallOutcome::failed(message);
                }
                match launch_result {
                    Ok(code) => {
                        child_started();
                        InstallOutcome::from_exit_code(code)
                    }
                    Err(message) => InstallOutcome::failed(message),
                }
            },
        );
        (outcome, Rc::try_unwrap(events).unwrap().into_inner())
    }

    #[test]
    fn mocked_native_handoff_maps_codes_and_places_callbacks_at_consent_and_child_start() {
        for (code, phase) in [
            (Some(0), InstallPhase::Completed),
            (Some(3010), InstallPhase::RestartRequired),
            (Some(1641), InstallPhase::RestartRequired),
            (Some(1602), InstallPhase::Cancelled),
            (Some(1223), InstallPhase::Cancelled),
            (Some(5), InstallPhase::Failed),
            (None, InstallPhase::Uncertain),
        ] {
            let (outcome, events) = run_fixture(Ok(code));
            assert_eq!(outcome.phase, phase);
            assert_eq!(outcome.exit_code, code);
            assert_eq!(events, ["verified", "prepared", "consent", "installing"]);
        }
    }

    #[test]
    fn failed_launch_does_not_claim_installing_and_consent_failure_stops_launch() {
        let (outcome, events) = run_fixture(Err("native launch failed".into()));
        assert_eq!(outcome.phase, InstallPhase::Failed);
        assert_eq!(outcome.exit_code, None);
        assert_eq!(events, ["verified", "prepared", "consent"]);

        let events = Rc::new(RefCell::new(Vec::new()));
        let consent = Rc::clone(&events);
        let outcome = run_tracked(
            Path::new("fixture-installer.exe"),
            |_| Ok(()),
            |_| Ok(()),
            || Err("consent bookkeeping failed".into()),
            || {},
            move |(), before, _| {
                let Err(message) = before() else {
                    consent.borrow_mut().push("launch");
                    return InstallOutcome::from_exit_code(Some(0));
                };
                InstallOutcome::failed(message)
            },
        );
        assert_eq!(outcome.message, "consent bookkeeping failed");
        assert!(events.borrow().is_empty());
    }

    #[test]
    fn signature_or_native_preparation_failure_stops_before_consent() {
        let mut consent_calls = 0;
        let outcome = run_tracked(
            Path::new("fixture-installer.exe"),
            |_| Err("signature rejected".into()),
            |_| Ok(()),
            || {
                consent_calls += 1;
                Ok(())
            },
            || {},
            |(), before, installing| {
                if let Err(message) = before() {
                    return InstallOutcome::failed(message);
                }
                installing();
                InstallOutcome::from_exit_code(Some(0))
            },
        );
        assert_eq!(outcome.message, "signature rejected");
        assert_eq!(consent_calls, 0);

        let outcome = run_tracked(
            Path::new("fixture-installer.exe"),
            |_| Ok(()),
            |_| Err("native preparation failed".into()),
            || {
                consent_calls += 1;
                Ok(())
            },
            || {},
            |(), before, installing| {
                if let Err(message) = before() {
                    return InstallOutcome::failed(message);
                }
                installing();
                InstallOutcome::from_exit_code(Some(0))
            },
        );
        assert_eq!(outcome.message, "native preparation failed");
        assert_eq!(consent_calls, 0);
    }

    #[test]
    fn completion_message_preserves_settings_guidance() {
        let outcome = InstallOutcome::from_exit_code(Some(0));
        assert!(outcome
            .message
            .contains("does not enable mapping or visibility controls"));
    }
}
