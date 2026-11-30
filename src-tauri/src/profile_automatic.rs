//! Native automatic selection uses the same one-use staging and coordinator as
//! explicit Apply. Process sessions are reverified after slow preparation.
use super::*;
#[path = "profile_game_orchestration.rs"]
mod launch;
use crate::profile_automatic_store::{Settings, Store};
use osg_profiles::{
    activation::{Decision, Locks, Reconciler, Rule, Target, VerifiedGame},
    session::SelectionMode,
};
use std::{path::PathBuf, sync::OnceLock};

const PERIPHERAL_RETRY_BASE: std::time::Duration = std::time::Duration::from_secs(5);
const PERIPHERAL_RETRY_MAX: std::time::Duration = std::time::Duration::from_secs(30);
const VEHICLE_RETRY_DELAY: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Clone)]
struct PeripheralAttempt {
    owner: crate::profile_session::RunOwner,
    at: std::time::Instant,
    failures: u8,
}

fn peripheral_retry_delay(failures: u8) -> std::time::Duration {
    let exponent = failures.saturating_sub(1).min(3);
    let multiplier = 1_u32.checked_shl(u32::from(exponent)).unwrap_or(u32::MAX);
    PERIPHERAL_RETRY_BASE
        .saturating_mul(multiplier)
        .min(PERIPHERAL_RETRY_MAX)
}

fn peripheral_retry_blocked(
    last: Option<&PeripheralAttempt>,
    owner: &crate::profile_session::RunOwner,
    now: std::time::Instant,
) -> bool {
    last.is_some_and(|attempt| {
        attempt.owner == *owner
            && now.saturating_duration_since(attempt.at) < peripheral_retry_delay(attempt.failures)
    })
}

fn record_peripheral_attempt(
    last: &mut Option<PeripheralAttempt>,
    owner: crate::profile_session::RunOwner,
    result: &Result<(), String>,
    now: std::time::Instant,
) {
    let failures = if result.is_ok() {
        0
    } else {
        last.as_ref()
            .filter(|attempt| attempt.owner == owner)
            .map_or(1, |attempt| attempt.failures.saturating_add(1))
    };
    *last = Some(PeripheralAttempt {
        owner,
        at: now,
        failures,
    });
}

struct State {
    settings: Settings,
    read_only: bool,
    epoch: u64,
    reconciler: Reconciler,
    status: &'static str,
    message: String,
    conflicts: Vec<String>,
    target: Option<Target>,
    last_attempt: Option<Target>,
    last_vehicle_attempt: Option<(crate::profile_session::RunOwner, String, std::time::Instant)>,
    last_peripheral_attempt: Option<PeripheralAttempt>,
    last_view: Option<crate::profile_read_models::AutomaticSnapshot>,
}

pub(super) struct Runtime {
    store: Store,
    state: Mutex<State>,
    // Emergency inhibition never waits for a disk write or policy-state mutex.
    emergency: crate::profile_read_models::Emergency,
    observer: OnceLock<crate::profile_read_models::AutomaticObserver>,
    pending_controls: AtomicUsize,
    pub(super) wake: Arc<osg_streams::NativeWake>,
}
pub(super) struct ControlRequest<'a>(&'a Runtime);
impl Drop for ControlRequest<'_> {
    fn drop(&mut self) {
        if self.0.pending_controls.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.wake.notify();
        }
    }
}
impl Runtime {
    pub(super) fn new(path: Option<PathBuf>) -> Self {
        let store = Store::new(path);
        let (settings, error) = match store.load() {
            Ok(settings) => (settings.unwrap_or_default(), None),
            Err(error) => (Settings::default(), Some(error)),
        };
        Self {
            store,
            state: Mutex::new(State {
                settings,
                read_only: error.is_some(),
                epoch: 0,
                reconciler: Reconciler::default(),
                status: if error.is_some() {
                    "blocked"
                } else {
                    "waiting"
                },
                message: error.unwrap_or_default(),
                conflicts: vec![],
                target: None,
                last_attempt: None,
                last_vehicle_attempt: None,
                last_peripheral_attempt: None,
                last_view: None,
            }),
            emergency: crate::profile_read_models::Emergency::new(false),
            observer: OnceLock::new(),
            pending_controls: AtomicUsize::new(0),
            wake: Arc::new(Default::default()),
        }
    }
    pub(crate) fn observe_read_model(
        &self,
        observer: crate::profile_read_models::AutomaticObserver,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let snapshot = self.captured_view(&state);
        state.last_view = Some(snapshot.clone());
        let _ = self.observer.set(observer.clone());
        observer(crate::profile_read_models::AutomaticChange::Snapshot(
            snapshot,
        ));
        self.emergency.observe(observer);
    }
    fn captured_view(&self, state: &State) -> crate::profile_read_models::AutomaticSnapshot {
        crate::profile_read_models::AutomaticSnapshot {
            schema_version: 1,
            preferred_profiles: state.settings.preferred_profiles.clone(),
            mode: state.settings.mode,
            manual_profile_id: state.settings.manual_profile_id.clone(),
            rules: state.settings.rules.clone(),
            status: state.status.into(),
            message: state.message.clone(),
            conflicts: state.conflicts.clone(),
            last_attempt: state.last_attempt.clone(),
            target: state.target.clone(),
            read_only: state.read_only,
        }
    }
    fn notify_state(&self, state: &mut State) {
        let Some(observer) = self.observer.get() else {
            return;
        };
        let next = self.captured_view(&state);
        if state.last_view.as_ref() == Some(&next) {
            return;
        }
        state.last_view = Some(next.clone());
        observer(crate::profile_read_models::AutomaticChange::Snapshot(next));
    }
    fn config(&self) -> (Settings, u64, bool) {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        (state.settings.clone(), state.epoch, state.read_only)
    }
    pub(super) fn view(&self) -> Value {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let (status, message) = if self.emergency.load(Ordering::Acquire) {
            ("blocked","Deactivation or a failed profile control prevents automatic activation. Resolve the reported error, then select Automatic explicitly to resume.")
        } else {
            (state.status, state.message.as_str())
        };
        json!({"schemaVersion":1,"mode":state.settings.mode,"manualProfileId":state.settings.manual_profile_id,"rules":state.settings.rules,"status":status,"message":message,"conflicts":state.conflicts,"lastAttempt":state.last_attempt,"target":state.target,"readOnly":state.read_only})
    }
    pub(super) fn settings_snapshot(&self) -> Value {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        json!({"settings":state.settings,"readOnly":state.read_only})
    }
    fn change(&self, edit: impl FnOnce(&mut Settings) -> Result<(), String>) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.read_only {
            return Err(
                "Repair native automatic profile settings before changing selection rules.".into(),
            );
        }
        let mut next = state.settings.clone();
        edit(&mut next)?;
        next.validate()?;
        let next_epoch = state
            .epoch
            .checked_add(1)
            .ok_or("Automatic profile control epoch exhausted.")?;
        self.store.save(&next)?;
        state.epoch = next_epoch;
        state.settings = next;
        state.conflicts.clear();
        state.status = if state.settings.mode == SelectionMode::Manual {
            "manual"
        } else {
            "waiting"
        };
        state.message = if state.settings.mode == SelectionMode::Manual {
            "Activate or deactivate profiles manually. Automatic mode follows your game rules."
                .into()
        } else {
            "Waiting for verified native game contexts.".into()
        };
        self.notify_state(&mut state);
        Ok(())
    }
    pub(super) fn control(&self, command: &str) {
        if command == "profile_stop" {
            self.emergency.store(true, Ordering::Release);
        }
    }
    pub(super) fn begin_control(&self, command: &str) -> Option<ControlRequest<'_>> {
        if !matches!(
            command,
            "profile_apply"
                | "profile_local_settings_save"
                | "profile_editor_save"
                | "profile_game_launch"
                | "profile_select"
                | "profile_selection_mode"
                | "profile_game_rule_save"
                | "profile_game_rule_remove"
                | "profile_game_preference_save"
                | "profile_game_preference_remove"
                | "profile_recover"
                | "profile_stop"
        ) {
            return None;
        }
        self.pending_controls.fetch_add(1, Ordering::AcqRel);
        Some(ControlRequest(self))
    }
    pub(super) fn pending(&self) -> bool {
        self.pending_controls.load(Ordering::Acquire) != 0
    }
    pub(super) fn retry_event(&self) {
        // Cancellation/admission itself uses Manager's atomic epoch. This one
        // only permits an explicit operator event to retry an automatic intent.
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(next) = state.epoch.checked_add(1) {
            state.epoch = next;
        } else {
            state.read_only = true;
            state.status = "blocked";
            state.message = "Automatic profile control epoch exhausted.".into();
        }
        self.notify_state(&mut state);
        drop(state);
        self.wake.notify();
    }
    fn note(&self, epoch: u64, decision: &Decision) -> Option<Target> {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.epoch != epoch || state.read_only {
            return None;
        }
        let result = match decision {
            Decision::Hold(message) => {
                state.status = if state.settings.mode == SelectionMode::Manual {
                    "manual"
                } else {
                    "blocked"
                };
                state.message = message.clone();
                state.conflicts.clear();
                None
            }
            Decision::Conflict(games) => {
                state.status = "conflict";
                state.message =
                    "Equal highest-priority game rules conflict; the active profile is unchanged."
                        .into();
                state.conflicts = games.clone();
                None
            }
            Decision::RetainActive(target) => {
                if state.status != "active" || state.target.as_ref() != Some(target) {
                    state.message = "The matching profile is active; game routes follow the current verified process.".into();
                }
                state.status = "active";
                state.target = Some(target.clone());
                state.conflicts.clear();
                None
            }
            Decision::Select(target) => {
                state.conflicts.clear();
                let Some(next) = state.reconciler.next(decision, epoch) else {
                    self.notify_state(&mut state);
                    return None;
                };
                state.target = Some(target.clone());
                state.last_attempt = Some(target.clone());
                state.status = "preparing";
                state.message = "Preparing the saved profile for activation.".into();
                Some(next)
            }
        };
        self.notify_state(&mut state);
        result
    }
    fn finish(
        &self,
        epoch: u64,
        target: Target,
        result: &Result<(), String>,
        enumeration_changed: bool,
    ) {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.epoch != epoch {
            return;
        }
        let restart_notice = result.is_ok() && target.game_id.is_some() && enumeration_changed;
        state.target = Some(target);
        state.status = if result.is_ok() { "active" } else { "failed" };
        state.message=match result{Ok(())=>"Automatic mode activated the saved profile. Process polling does not replay its actions.".into(),Err(error)=>error.clone()};
        if restart_notice {
            state.message.push_str(" This profile changes controller availability; the running game may need a restart to see it.");
        }
        self.notify_state(&mut state);
    }
}

impl GatewayManager {
    fn start_admitted_peripheral_reconnect(
        &self,
        candidate: &crate::profile_session::Candidate,
        owner: &crate::profile_session::RunOwner,
        fingerprint: &str,
    ) -> Result<Option<String>, String> {
        self.guard_retired_recovery()?;
        let coordinator = self
            .profile_session
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !coordinator.validates(owner) {
            return Err(
                "The active profile changed before peripheral reconnection admission.".into(),
            );
        }
        if coordinator.peripheral_change() != Some((owner.clone(), fingerprint.to_owned())) {
            return Err(
                "Peripheral readiness changed during preparation; no stale device was activated."
                    .into(),
            );
        }
        drop(coordinator);
        Ok(self.start_peripheral_profile_reconnect(candidate).ok())
    }

    /// Only peripherals captured as absent may request a native rebind. The
    /// running source stays immutable; fresh ownership and baselines use the
    /// same staged handoff as Apply and vehicle changes.
    fn poll_peripheral_profile(&self) {
        if self.closed.load(Ordering::Acquire)
            || self.profile_pending.load(Ordering::Acquire) != 0
            || self.profile_automatic.pending()
        {
            return;
        }
        let changed = self
            .profile_session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .peripheral_change();
        let Some((owner, fingerprint)) = changed else {
            return;
        };
        {
            let state = self
                .profile_automatic
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if peripheral_retry_blocked(
                state.last_peripheral_attempt.as_ref(),
                &owner,
                std::time::Instant::now(),
            ) {
                return;
            }
        }
        let previous = self.profile_pending.fetch_add(1, Ordering::AcqRel);
        let _pending = PendingProfileApply(&self.profile_pending);
        if previous != 0 {
            return;
        }
        let captured = (|| {
            let _admission = self
                .profile_admission
                .write()
                .unwrap_or_else(|p| p.into_inner());
            if self.closed.load(Ordering::Acquire)
                || self.profile_pending.load(Ordering::Acquire) != 1
                || self.profile_automatic.pending()
            {
                return Err(
                    "Peripheral reconnection was cancelled by a newer native control.".to_owned(),
                );
            }
            let coordinator = self
                .profile_session
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if coordinator.peripheral_change() != Some((owner.clone(), fingerprint.clone())) {
                return Err("Peripheral readiness changed before reconnection.".into());
            }
            let epoch = self.profile_admission_epoch.load(Ordering::Acquire);
            coordinator.peripheral_candidate(&owner, epoch)
        })();
        let Ok(candidate) = captured else {
            return;
        };
        let epoch = candidate.admission_epoch.unwrap();
        let activation_id = std::cell::RefCell::new(None);
        let result = crate::profile_session::apply_staged_admitted_checked(
            &self.profile_session,
            candidate,
            |candidate| self.prepare_profile_at(candidate, epoch),
            |candidate| {
                let admission = self
                    .profile_admission
                    .write()
                    .unwrap_or_else(|p| p.into_inner());
                let game = self
                    .game_admission
                    .read()
                    .unwrap_or_else(|p| p.into_inner());
                if self.closed.load(Ordering::Acquire)
                    || self.profile_admission_epoch.load(Ordering::Acquire) != epoch
                    || self.profile_automatic.pending()
                {
                    return Err(
                        "Peripheral reconnection was cancelled by a newer native control."
                            .to_owned(),
                    );
                }
                *activation_id.borrow_mut() =
                    self.start_admitted_peripheral_reconnect(&candidate, &owner, &fingerprint)?;
                self.note_profile_activation(
                    epoch,
                    "reconnecting-peripherals",
                    "Applying fresh device baselines and reconnecting available profile devices…",
                );
                Ok((admission, game))
            },
            |coordinator| self.commit_profile_apply(coordinator, epoch),
            Some(&Some(owner.clone())),
        );
        if let Some(id) = activation_id.into_inner() {
            self.finish_profile_activation(
                &id,
                &match &result {
                    Ok(()) => json!({"ok":true}),
                    Err(error) => json!({"ok":false,"error":error}),
                },
            );
        }
        record_peripheral_attempt(
            &mut self
                .profile_automatic
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .last_peripheral_attempt,
            owner,
            &result,
            std::time::Instant::now(),
        );
    }
    /// Vehicle selection follows the running profile in both Manual and
    /// Automatic mode. Reuse the same guarded, one-use handoff as a saved edit.
    fn poll_vehicle_profile(&self) {
        if self.closed.load(Ordering::Acquire)
            || self.profile_pending.load(Ordering::Acquire) != 0
            || self.profile_automatic.pending()
        {
            return;
        }
        let changed = self
            .profile_session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .vehicle_change();
        let Some((owner, selection)) = changed else {
            return;
        };
        {
            let state = self
                .profile_automatic
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if state
                .last_vehicle_attempt
                .as_ref()
                .is_some_and(|(previous, vehicle, at)| {
                    previous == &owner
                        && vehicle == &selection
                        && at.elapsed() < VEHICLE_RETRY_DELAY
                })
            {
                return;
            }
        }
        let previous = self.profile_pending.fetch_add(1, Ordering::AcqRel);
        let _pending = PendingProfileApply(&self.profile_pending);
        if previous != 0 {
            return;
        }
        let capture = (|| {
            let _admission = self
                .profile_admission
                .write()
                .unwrap_or_else(|p| p.into_inner());
            if self.closed.load(Ordering::Acquire)
                || self.profile_pending.load(Ordering::Acquire) != 1
                || self.profile_automatic.pending()
            {
                return Err(
                    "Vehicle profile switch was cancelled by a newer native control.".to_owned(),
                );
            }
            let coordinator = self
                .profile_session
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if !coordinator.validates(&owner) {
                return Err("The active profile changed before vehicle switching.".into());
            }
            let epoch = self.profile_admission_epoch.load(Ordering::Acquire);
            coordinator.vehicle_candidate(&owner, epoch)
        })();
        if let Ok(candidate) = capture {
            let epoch = candidate.admission_epoch.unwrap();
            // Display the immutable running profile variant, even if its saved
            // source has since been edited. Progress must not block a handoff.
            let activation_id = self
                .start_vehicle_profile_switch(&candidate, &selection)
                .ok();
            self.profile_automatic
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .last_vehicle_attempt = Some((owner.clone(), selection, std::time::Instant::now()));
            let result = crate::profile_session::apply_staged_admitted_checked(
                &self.profile_session,
                candidate,
                |candidate| self.prepare_profile_at(candidate, epoch),
                |_| {
                    let admission = self
                        .profile_admission
                        .write()
                        .unwrap_or_else(|p| p.into_inner());
                    let game = self
                        .game_admission
                        .read()
                        .unwrap_or_else(|p| p.into_inner());
                    if self.closed.load(Ordering::Acquire)
                        || self.profile_admission_epoch.load(Ordering::Acquire) != epoch
                        || self.profile_automatic.pending()
                    {
                        return Err(
                            "Vehicle profile preparation was cancelled by a newer native control."
                                .to_owned(),
                        );
                    }
                    self.guard_retired_recovery()?;
                    self.note_profile_activation(
                        epoch,
                        "switching-vehicle",
                        "Applying the current vehicle settings and retaining Base settings…",
                    );
                    Ok((admission, game))
                },
                |coordinator| self.commit_profile_apply(coordinator, epoch),
                Some(&Some(owner.clone())),
            );
            if let Err(error) = &result {
                self.profile_session
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .vehicle_switch_failed(&owner, error);
            }
            if let Some(id) = activation_id {
                self.finish_profile_activation(
                    &id,
                    &match result {
                        Ok(()) => json!({"ok":true}),
                        Err(error) => json!({"ok":false,"error":error}),
                    },
                );
            }
        }
    }
    pub(super) fn restore_automatic_selection(&self) {
        let (settings, _, read_only) = self.profile_automatic.config();
        if read_only {
            return;
        }
        let mut profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
        let id = if profiles.compile_source(&settings.manual_profile_id).is_ok() {
            settings.manual_profile_id.as_str()
        } else {
            osg_profiles::DEFAULT_PROFILE_ID
        };
        let _ = profiles
            .request(&json!({"command":"profile_select","id":id,"selectionSource":"manual"}));
        let _ = profiles.request(&json!({"command":"profile_selection_mode","mode":settings.mode}));
        drop(profiles);
    }
    pub(super) fn automatic_response(&self) -> Result<Value, String> {
        let mut response = self
            .profiles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .request(&json!({"command":"profile_status"}))?;
        self.decorate_profile_session(&mut response);
        Ok(response)
    }
    pub(super) fn automatic_manual_pin(&self, id: &str) -> Result<(), String> {
        // A malformed optional automation file already blocks every automatic
        // startup. Preserve it while permitting an explicit healthy profile to
        // run manually; its corruption must not disable Default-only operation.
        {
            let mut state = self
                .profile_automatic
                .state
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if state.read_only {
                let mut next = state.settings.clone();
                next.mode = SelectionMode::Manual;
                next.manual_profile_id = id.into();
                next.validate()?;
                state.epoch = state
                    .epoch
                    .checked_add(1)
                    .ok_or("Automatic profile control epoch exhausted.")?;
                state.settings = next;
                self.profile_automatic.notify_state(&mut state);
                return Ok(());
            }
        }
        let result = self.profile_automatic.change(|settings| {
            settings.mode = SelectionMode::Manual;
            settings.manual_profile_id = id.into();
            Ok(())
        });
        if result.is_err() {
            self.profile_automatic
                .emergency
                .store(true, Ordering::Release);
        }
        result
    }
    pub(super) fn automatic_stop_pin(&self) -> Result<(), String> {
        // Called only after emergency neutralization, so a slow settings write
        // cannot delay revocation or leave held outputs running.
        let selected = self
            .profiles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .request(&json!({"command":"profile_status"}))?["session"]["selectedProfileId"]
            .as_str()
            .unwrap_or(osg_profiles::DEFAULT_PROFILE_ID)
            .to_owned();
        if let Err(error) = self.automatic_manual_pin(&selected) {
            let _ = self
                .profile_session
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .stop();
            return Err(format!("Profile deactivated, but Manual mode could not be persisted: {error}. Explicitly repair/recover before Automatic."));
        }
        self.profiles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .request(&json!({"command":"profile_selection_mode","mode":"manual"}))?;
        Ok(())
    }
    pub(super) fn automatic_request(&self, request: &Value) -> Result<Value, String> {
        let command = request["command"]
            .as_str()
            .ok_or("Choose an automatic profile operation.")?;
        let fields: &[&str] = match command {
            "profile_automatic_status" => &[],
            "profile_selection_mode" => &["mode"],
            "profile_game_rule_save" => &["gameId", "profileId", "priority", "enabled"],
            "profile_game_rule_remove" => &["gameId"],
            _ => return Err("Unknown automatic profile operation.".into()),
        };
        if request
            .as_object()
            .ok_or("Automatic profile control requires an object.")?
            .keys()
            .any(|key| key != "command" && !fields.contains(&key.as_str()))
        {
            return Err("Unknown field in automatic profile request.".into());
        }
        match command {
            "profile_automatic_status" => {}
            "profile_selection_mode" => {
                let mode: SelectionMode = serde_json::from_value(request["mode"].clone())
                    .map_err(|_| "Choose Manual or Automatic mode.")?;
                let selected = self
                    .profiles
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .request(&json!({"command":"profile_status"}))?["session"]["selectedProfileId"]
                    .as_str()
                    .ok_or("The native selected profile identity is missing.")?
                    .to_owned();
                self.profile_automatic.change(|settings| {
                    settings.mode = mode;
                    if mode == SelectionMode::Manual {
                        settings.manual_profile_id = selected;
                    }
                    Ok(())
                })?;
                self.profiles
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .request(request)?;
                if mode == SelectionMode::Automatic {
                    self.profile_automatic
                        .emergency
                        .store(false, Ordering::Release);
                }
            }
            "profile_game_rule_save" => {
                let game = request["gameId"]
                    .as_str()
                    .filter(|game| osg_profiles::activation::valid_game_id(game))
                    .ok_or("Choose a valid game rule.")?;
                let id = request["profileId"]
                    .as_str()
                    .ok_or("Choose a saved unified profile.")?;
                let priority = request["priority"]
                    .as_i64()
                    .and_then(|p| i16::try_from(p).ok())
                    .ok_or("Choose an explicit integer priority from -32768 to 32767.")?;
                let enabled = request["enabled"]
                    .as_bool()
                    .ok_or("Rule enabled must be a boolean.")?;
                let (document, _, read_only) = self
                    .profiles
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .compile_source(id)?;
                if read_only {
                    return Err("Repair profile storage before saving an activation rule.".into());
                }
                if enabled
                    && !document.eligibility.game_ids.is_empty()
                    && !document.eligibility.game_ids.iter().any(|id| id == game)
                {
                    return Err("The saved profile is not eligible for this game.".into());
                }
                let (settings, _, _) = self.profile_automatic.config();
                let identity = match self.games.profile_activation_identity(game) {
                    Ok(identity) => identity,
                    Err(error) if !enabled => settings
                        .rules
                        .iter()
                        .find(|rule| rule.identity.game_id == game)
                        .map(|rule| rule.identity.clone())
                        .ok_or(error)?,
                    Err(error) => return Err(error),
                };
                self.profile_automatic.change(|settings| {
                    settings.rules.retain(|rule| rule.identity.game_id != game);
                    settings.rules.push(Rule {
                        identity,
                        profile_id: id.into(),
                        priority,
                        enabled,
                    });
                    settings
                        .rules
                        .sort_by(|a, b| a.identity.game_id.cmp(&b.identity.game_id));
                    Ok(())
                })?;
            }
            _ => {
                let game = request["gameId"]
                    .as_str()
                    .ok_or("Choose a saved game rule.")?;
                self.profile_automatic.change(|settings| {
                    let before = settings.rules.len();
                    settings.rules.retain(|rule| rule.identity.game_id != game);
                    if settings.rules.len() == before {
                        return Err("No activation rule exists for this game.".into());
                    }
                    Ok(())
                })?;
            }
        }
        self.automatic_response()
    }
    fn automatic_decision(&self) -> Result<(Decision, Vec<VerifiedGame>, u64), String> {
        let (settings, epoch, read_only) = self.profile_automatic.config();
        if read_only {
            return Ok((
                Decision::Hold(
                    "Repair native automatic profile settings before activation.".into(),
                ),
                vec![],
                epoch,
            ));
        }
        let (status, active_game_context) = {
            let session = self
                .profile_session
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            (
                session.status().clone(),
                session.active_game_context().map(str::to_owned),
            )
        };
        let locks = Locks {
            emergency_stopped: self.profile_automatic.emergency.load(Ordering::Acquire),
            recovery_needed: status.state == crate::profile_session::State::RecoveryNeeded,
            faulted: status.state == crate::profile_session::State::Faulted,
        };
        if settings.mode == SelectionMode::Manual
            || locks.emergency_stopped
            || locks.recovery_needed
            || locks.faulted
        {
            return Ok((
                osg_profiles::activation::select(settings.mode, locks, &settings.rules, &[], &[])?,
                vec![],
                epoch,
            ));
        }
        let observed = match self.games.profile_activation_observations() {
            Ok(observed) => observed,
            Err(error) => return Ok((Decision::Hold(error), vec![], epoch)),
        };
        let profiles = self.context_documents()?;
        let mut rules = vec![];
        for game in &observed {
            match launch::context_choice(&settings, &game.identity.game_id, &profiles, None) {
                Ok(Some(profile)) => rules.push(Rule {
                    identity: game.identity.clone(),
                    profile_id: profile.id.clone(),
                    priority: settings
                        .rules
                        .iter()
                        .find(|rule| {
                            rule.enabled
                                && rule.identity == game.identity
                                && rule.profile_id == profile.id
                        })
                        .map(|rule| rule.priority)
                        .unwrap_or(0),
                    enabled: true,
                }),
                Ok(None) => {}
                Err(error) => return Ok((Decision::Hold(error), observed, epoch)),
            }
        }
        if rules.is_empty() {
            return Ok((
                Decision::Hold("Waiting for a running game with a saved profile context; the active hardware profile is retained.".into()),
                observed,
                epoch,
            ));
        }
        let decision =
            osg_profiles::activation::select(settings.mode, locks, &rules, &observed, &profiles)?;
        if let Decision::Select(target) = &decision {
            if matches!(
                status.state,
                crate::profile_session::State::Running | crate::profile_session::State::Degraded
            ) && status
                .owner
                .as_ref()
                .is_some_and(|owner| owner.profile_id == target.profile_id)
                && active_game_context == target.game_id
            {
                return Ok((Decision::RetainActive(target.clone()), observed, epoch));
            }
        }
        Ok((decision, observed, epoch))
    }
    pub(super) fn poll_automatic(&self) {
        if self.closed.load(Ordering::Acquire)
            || self.profile_pending.load(Ordering::Acquire) != 0
            || self.profile_automatic.pending()
        {
            return;
        }
        let (decision, observed, epoch) = match self.automatic_decision() {
            Ok(decision) => decision,
            Err(_) => return,
        };
        if !matches!(decision, Decision::Select(_)) {
            self.profile_automatic.note(epoch, &decision);
            return;
        }
        let previous = self.profile_pending.fetch_add(1, Ordering::AcqRel);
        let _pending = PendingProfileApply(&self.profile_pending);
        if previous != 0 {
            return;
        }
        let (admission_epoch, target) = {
            let _admission = self
                .profile_admission
                .write()
                .unwrap_or_else(|p| p.into_inner());
            if self.profile_pending.load(Ordering::Acquire) != 1 || self.profile_automatic.pending()
            {
                return;
            }
            let Some(target) = self.profile_automatic.note(epoch, &decision) else {
                return;
            };
            self.invalidate_learning();
            (self.profile_admission_epoch.load(Ordering::Acquire), target)
        };
        let activation_id = match self.start_native_profile_activation(
            &target.profile_id,
            admission_epoch,
            "automatic",
            target.game_id.as_deref(),
        ) {
            Ok(id) => id,
            Err(error) => {
                self.profile_automatic
                    .finish(epoch, target, &Err(error), false);
                return;
            }
        };
        let mut enumeration_changed = false;
        let result = (|| {
            let (document, assignments, read_only, virtual_slots) = self
                .profiles
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .compile_virtual_source(&target.profile_id)?;
            self.capture_profile_activation_id(&activation_id, &document, &assignments);
            enumeration_changed =
                crate::games::launch::enumeration_intents(&document).requires_startup_notice();
            let proof = target
                .game_id
                .as_ref()
                .and_then(|id| {
                    observed.iter().find(|game| {
                        &game.identity.game_id == id
                            && Some(&game.process_session) == target.process_session.as_ref()
                    })
                })
                .cloned();
            crate::profile_session::apply_staged_admitted(
                &self.profile_session,
                crate::profile_session::Candidate {
                    virtual_slots,
                    launch_preparation: false,
                    document,
                    assignments,
                    read_only,
                    game_id: target.game_id.clone(),
                    admission_epoch: Some(admission_epoch),
                    stage: None,
                },
                |candidate| self.prepare_profile_at(candidate, admission_epoch),
                |candidate| {
                    let admission = self
                        .profile_admission
                        .write()
                        .unwrap_or_else(|p| p.into_inner());
                    let game_admission = self
                        .game_admission
                        .read()
                        .unwrap_or_else(|p| p.into_inner());
                    if self.closed.load(Ordering::Acquire)
                        || self.profile_admission_epoch.load(Ordering::Acquire) != admission_epoch
                        || self.profile_pending.load(Ordering::Acquire) != 1
                        || self.profile_automatic.pending()
                    {
                        return Err("Automatic profile preparation was cancelled by a newer native control.".into());
                    }
                    self.guard_retired_recovery()?;
                    let (current, _, current_epoch) = self.automatic_decision()?;
                    if current_epoch != epoch || current != Decision::Select(target.clone()) {
                        return Err("Automatic profile selection changed during preparation; no stale context was activated.".into());
                    }
                    if let Some(proof) = &proof {
                        self.games.validate_profile_activation(proof)?;
                    }
                    let mut profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
                    let (document, assignments, read_only, virtual_slots) =
                        profiles.compile_virtual_source(&target.profile_id)?;
                    candidate
                        .stage
                        .as_ref()
                        .ok_or("Automatic native preparation is missing.")?
                        .validate(&crate::profile_session::Candidate {
                            virtual_slots,
                            launch_preparation: false,
                            document,
                            assignments,
                            read_only,
                            game_id: candidate.game_id.clone(),
                            admission_epoch: candidate.admission_epoch,
                            stage: None,
                        })?;
                    profiles.request(&json!({"command":"profile_select","id":target.profile_id,"selectionSource":"automatic"}))?;
                    Ok((admission, game_admission))
                },
                |coordinator| self.commit_profile_apply(coordinator, admission_epoch),
            )
        })();
        self.profile_automatic
            .finish(epoch, target, &result, enumeration_changed);
        self.finish_profile_activation(
            &activation_id,
            &match result {
                Ok(()) => json!({"ok":true}),
                Err(error) => json!({"ok":false,"error":error}),
            },
        );
    }
    /// Explicitly install the native background owner for desktop/service hosts.
    /// A Weak reference avoids a permanent manager/worker ownership cycle.
    pub fn start_automatic(self: &Arc<Self>) {
        let mut worker = self
            .profile_automatic_worker
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if worker.is_some() || self.profile_closed.load(Ordering::Acquire) {
            return;
        }
        let weak = Arc::downgrade(self);
        let closed = self.profile_closed.clone();
        let wake = self.profile_automatic.wake.clone();
        self.games.read_model_signal().watch_automatic(&wake);
        self.profile_resources.watch_reconnect_catalogue(&wake);
        *worker = std::thread::Builder::new()
            .name("profile-automatic-selection".into())
            .spawn(move || {
                if wake.bind_thread(std::thread::current()).is_err() {
                    return;
                }
                while !closed.load(Ordering::Acquire) {
                    let observed = wake.observed();
                    let Some(manager) = weak.upgrade() else {
                        break;
                    };
                    let cycle_started = std::time::Instant::now();
                    manager.poll_vehicle_profile();
                    manager.poll_peripheral_profile();
                    manager.poll_automatic();
                    let wait = manager
                        .automatic_reconciliation_wait(cycle_started, std::time::Instant::now());
                    drop(manager);
                    if !closed.load(Ordering::Acquire) {
                        wake.wait_scheduled(observed, wait);
                    }
                }
            })
            .ok();
    }

    fn automatic_reconciliation_wait(
        &self,
        cycle_started: std::time::Instant,
        now: std::time::Instant,
    ) -> Option<std::time::Duration> {
        let owner = self
            .profile_session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .status()
            .owner
            .clone()?;
        let state = self
            .profile_automatic
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let vehicle = state
            .last_vehicle_attempt
            .as_ref()
            .filter(|(previous, _, _)| previous == &owner)
            .and_then(|(_, _, at)| at.checked_add(VEHICLE_RETRY_DELAY));
        let peripheral = state
            .last_peripheral_attempt
            .as_ref()
            .filter(|attempt| attempt.owner == owner)
            .and_then(|attempt| {
                attempt
                    .at
                    .checked_add(peripheral_retry_delay(attempt.failures))
            });
        // A deadline that elapsed during this cycle still needs a wake.
        [vehicle, peripheral]
            .into_iter()
            .flatten()
            .filter(|deadline| *deadline > cycle_started)
            .map(|deadline| deadline.saturating_duration_since(now))
            .min()
    }
}

#[cfg(test)]
#[path = "profile_automatic_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "profile_automatic_read_model_tests.rs"]
mod read_model_tests;
