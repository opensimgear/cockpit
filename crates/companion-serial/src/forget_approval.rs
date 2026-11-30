//! One-shot device settings deletion, bound to the existing native worker.
use super::*;
use std::sync::atomic::AtomicU8;

const STALE: &str = "The selected USB companion changed. Request approval again.";
pub const USB_FORGET_OUTCOME_UNCERTAIN: &str =
    "The USB companion settings removal outcome is uncertain.";
const TIMEOUT: Duration = Duration::from_secs(3);
const PENDING: u8 = 0;
const WRITING: u8 = 1;
const CANCELLED: u8 = 2;

#[derive(Clone)]
pub struct UsbForgetApproval {
    port: String,
    companion: String,
    state: Arc<Mutex<Value>>,
    fence: Arc<Mutex<bool>>,
    epoch: Value,
    device: Value,
    hub: Hub,
    snapshot: Value,
    consumed: Arc<AtomicBool>,
    admission: Arc<AtomicU8>,
}
impl UsbForgetApproval {
    pub fn port(&self) -> &str {
        &self.port
    }
    pub fn companion_id(&self) -> &str {
        &self.companion
    }
    pub fn summary(&self) -> Value {
        json!({"port":self.port,"companionId":self.companion,
            "connectionMode":self.device["connectionMode"],"setupSaved":true})
    }
    fn validate(&self, public: &Arc<Mutex<Value>>) -> Result<(), String> {
        let host = self.hub.command(&json!({"command":"companion_status"}))?;
        if host["snapshotToken"] != self.snapshot || !paired(&host, &self.companion) {
            return Err(STALE.into());
        }
        if !*self.fence.lock().unwrap_or_else(|p| p.into_inner()) {
            return Err(STALE.into());
        }
        self.validate_state(public)
    }
    fn validate_state(&self, public: &Arc<Mutex<Value>>) -> Result<(), String> {
        let state = public.lock().unwrap_or_else(|p| p.into_inner());
        if !Arc::ptr_eq(&self.state, public)
            || state["connected"] != true
            || state["ready"] != true
            || state["provisioning"] == true
            || state["_usbForgetEpoch"] != self.epoch
            || self.epoch.is_null()
            || fingerprint(&state["device"]) != self.device
            || self.admission.load(Ordering::SeqCst) == CANCELLED
        {
            return Err(STALE.into());
        }
        Ok(())
    }
}
fn paired(host: &Value, companion: &str) -> bool {
    host["clients"].as_array().is_some_and(|rows| {
        rows.iter()
            .any(|row| row["companionId"] == companion && row["kind"] == "esp32")
    })
}
fn fingerprint(device: &Value) -> Value {
    let mut value = json!({});
    for key in [
        "companionId",
        "setupSaved",
        "connectionMode",
        "ssid",
        "wifiPasswordSaved",
        "sessionId",
        "generation",
        "publicationHash",
        "firmwareVersion",
        "boardProfile",
    ] {
        value[key] = device[key].clone();
    }
    value
}
impl Manager {
    pub fn prepare_usb_forget_approval(
        &self,
        hub: &Hub,
        companion: &str,
    ) -> Result<UsbForgetApproval, String> {
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        let host = hub.command(&json!({"command":"companion_status"}))?;
        if !paired(&host, companion) {
            return Err("Choose a paired ESP32 companion.".into());
        }
        let links = self.links.lock().unwrap_or_else(|p| p.into_inner());
        let mut matching = links.values().filter(|link| {
            let state = link.state.lock().unwrap_or_else(|p| p.into_inner());
            state["connected"] == true
                && state["ready"] == true
                && state["device"]["companionId"] == companion
        });
        let link = matching.next().ok_or(STALE)?;
        if matching.next().is_some() {
            return Err(STALE.into());
        }
        let state = link.state.lock().unwrap_or_else(|p| p.into_inner());
        if state["device"]["setupSaved"] != true {
            return Err(STALE.into());
        }
        let plan = UsbForgetApproval {
            port: link.port.clone(),
            companion: companion.into(),
            state: link.state.clone(),
            fence: link.forget_fence.clone(),
            epoch: state["_usbForgetEpoch"].clone(),
            device: fingerprint(&state["device"]),
            hub: hub.clone(),
            snapshot: host["snapshotToken"].clone(),
            consumed: Arc::new(AtomicBool::new(false)),
            admission: Arc::new(AtomicU8::new(PENDING)),
        };
        drop(state);
        plan.validate(&link.state)?;
        Ok(plan)
    }
    pub fn usb_forget_approved(
        &self,
        plan: &UsbForgetApproval,
        authorize: FlashAuthorization,
    ) -> Result<Value, String> {
        let (reply, result) = mpsc::sync_channel(1);
        {
            let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
            let links = self.links.lock().unwrap_or_else(|p| p.into_inner());
            let link = links.get(plan.port()).ok_or(STALE)?;
            if !Arc::ptr_eq(&plan.fence, &link.forget_fence) {
                return Err(STALE.into());
            }
            plan.validate(&link.state)?;
            if plan.consumed.swap(true, Ordering::SeqCst) {
                return Err("USB forget approval was already used.".into());
            }
            link.send(Action::ForgetApproved(plan.clone(), authorize, reply))?;
        }
        // A timed-out caller cannot authorize a later queued write.
        match result.recv_timeout(TIMEOUT * 3) {
            Ok(result) => result,
            Err(_) => Err(plan.cancel_wait()),
        }
    }
}
impl UsbForgetApproval {
    fn cancel_wait(&self) -> String {
        if self
            .admission
            .compare_exchange(PENDING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            "USB forget timed out before the write was admitted; no settings were removed.".into()
        } else {
            format!(
                "{USB_FORGET_OUTCOME_UNCERTAIN} USB forget did not return an authoritative result."
            )
        }
    }
}

pub(super) struct PendingForget {
    plan: UsbForgetApproval,
    authorize: FlashAuthorization,
    reply: Option<SyncSender<Result<Value, String>>>,
    nonce: String,
    at: Instant,
    write_started: bool,
    confirmed: bool,
}
impl PendingForget {
    pub(super) fn start(
        plan: UsbForgetApproval,
        authorize: FlashAuthorization,
        reply: SyncSender<Result<Value, String>>,
        public: &Arc<Mutex<Value>>,
        mut send: impl FnMut(&Value) -> Result<(), String>,
    ) -> Self {
        let mut pending = Self {
            plan,
            authorize,
            reply: Some(reply),
            nonce: uuid::Uuid::new_v4().to_string(),
            at: Instant::now(),
            write_started: false,
            confirmed: false,
        };
        let result = pending
            .plan
            .validate(public)
            .and_then(|_| send(&json!({"command":"status","requestId":pending.nonce})));
        if let Err(error) = result {
            pending.finish(Err(error));
        }
        pending
    }
    pub(super) fn finished(&self) -> bool {
        self.reply.is_none()
    }
    pub(super) fn confirmed(&self) -> bool {
        self.confirmed
    }
    pub(super) fn expire(&mut self) {
        if self.at.elapsed() >= TIMEOUT {
            self.finish(Err("USB forget status readback timed out.".into()));
        }
    }
    pub(super) fn delay(&self) -> Duration {
        TIMEOUT.saturating_sub(self.at.elapsed())
    }
    pub(super) fn interrupt(&mut self) {
        self.finish(Err(
            "Another USB operation interrupted the settings removal.".into(),
        ));
    }
    fn finish(&mut self, result: Result<Value, String>) {
        if let Some(reply) = self.reply.take() {
            let result = result.map_err(|error| {
                if self.write_started {
                    format!("{USB_FORGET_OUTCOME_UNCERTAIN} {error}")
                } else {
                    error
                }
            });
            let _ = reply.send(result);
        }
    }
    pub(super) fn observe(
        &mut self,
        frame: &Value,
        public: &Arc<Mutex<Value>>,
        mut send: impl FnMut(&Value) -> Result<(), String>,
    ) -> bool {
        if !accepts_status(frame, &self.nonce, None, None) {
            return false;
        }
        if self.write_started {
            if frame["setupSaved"] == false
                && frame["companionId"] == ""
                && frame["ssid"] == ""
                && frame["wifiPasswordSaved"] == false
            {
                let mut state = public.lock().unwrap_or_else(|p| p.into_inner());
                state["device"] = fingerprint(frame);
                state["device"]["status"] = frame["status"].clone();
                state["device"]["readyForArm"] = json!(false);
                state["_statusObservedMs"] = json!(status_clock_ms());
                state["stage"] = json!("Device settings removed");
                if let Some(fields) = state.as_object_mut() {
                    fields.remove("recovery");
                }
                drop(state);
                self.confirmed = true;
                self.finish(Ok(
                    json!({"companionId":self.plan.companion,"port":self.plan.port,
                    "forgotten":true,"setupSaved":false}),
                ));
            } else {
                self.finish(Err("The device did not confirm settings deletion.".into()));
            }
        } else {
            let result = (|| {
                self.plan.validate(public)?;
                if fingerprint(frame) != self.plan.device {
                    return Err(STALE.into());
                }
                let mut invoked = false;
                (self.authorize)(&mut || {
                    if invoked {
                        return Err("USB forget was already admitted.".into());
                    }
                    invoked = true;
                    let live = self.plan.fence.lock().unwrap_or_else(|p| p.into_inner());
                    if !*live {
                        return Err(STALE.into());
                    }
                    self.plan.validate_state(public)?;
                    self.plan
                        .admission
                        .compare_exchange(PENDING, WRITING, Ordering::SeqCst, Ordering::SeqCst)
                        .map_err(|_| {
                            "USB forget approval was cancelled or already written.".to_owned()
                        })?;
                    self.write_started = true;
                    send(&json!({"command":"forget"}))
                })?;
                if !self.write_started {
                    return Err("USB forget was not admitted.".into());
                }
                self.nonce = uuid::Uuid::new_v4().to_string();
                self.at = Instant::now();
                send(&json!({"command":"status","requestId":self.nonce}))
            })();
            if let Err(error) = result {
                self.finish(Err(error));
            }
        }
        true
    }
}
impl Drop for PendingForget {
    fn drop(&mut self) {
        self.finish(Err(
            "USB companion disconnected before forget could be confirmed.".into(),
        ));
    }
}

#[cfg(test)]
#[path = "forget_approval_tests.rs"]
mod tests;
