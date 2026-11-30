//! One-shot, native-authorized USB provisioning bound to an existing paired link.
use super::*;
use std::sync::atomic::AtomicU8;

const STALE: &str = "The selected USB companion changed. Request approval again.";
const TIMEOUT: Duration = Duration::from_secs(3);
const PENDING: u8 = 0;
const WRITING: u8 = 1;
const CANCELLED: u8 = 2;
pub const USB_PROVISION_OUTCOME_UNCERTAIN: &str = "The USB companion setup outcome is uncertain.";

/// Exact paired device and owned worker captured for one native setup write.
#[derive(Clone)]
pub struct UsbProvisionApproval {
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

impl UsbProvisionApproval {
    pub fn port(&self) -> &str {
        &self.port
    }
    pub fn companion_id(&self) -> &str {
        &self.companion
    }
    /// Safe captured device status; Wi-Fi passwords are never present here.
    pub fn device(&self) -> &Value {
        &self.device
    }
    pub fn summary(&self) -> Value {
        json!({"port":self.port,"companionId":self.companion,"device":self.device})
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
        if self.admission.load(Ordering::SeqCst) == CANCELLED {
            return Err("USB setup approval was cancelled before native dispatch.".into());
        }
        let state = public.lock().unwrap_or_else(|p| p.into_inner());
        if !Arc::ptr_eq(&self.state, public)
            || state["connected"] != true
            || state["ready"] != true
            || state["provisioning"] == true
            || state["_usbForgetEpoch"] != self.epoch
            || self.epoch.is_null()
            || fingerprint(&state["device"]) != self.device_fingerprint()
        {
            return Err(STALE.into());
        }
        Ok(())
    }

    fn device_fingerprint(&self) -> Value {
        fingerprint(&self.device)
    }
    fn cancel_wait(&self) -> String {
        match self.admission.compare_exchange(PENDING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst) {
            Ok(_) | Err(CANCELLED) => "USB setup timed out before the write was admitted; no settings were sent.".into(),
            Err(_) => format!("{USB_PROVISION_OUTCOME_UNCERTAIN} The native setup did not return an authoritative result."),
        }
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
        "name",
        "setupSaved",
        "connectionMode",
        "ssid",
        "wifiPasswordSaved",
        "sessionId",
        "generation",
        "publicationHash",
        "firmwareVersion",
        "boardProfile",
        "renderProfile",
    ] {
        value[key] = device[key].clone();
    }
    value
}

fn safe_device(device: &Value) -> Value {
    fingerprint(device)
}

impl Manager {
    /// Capture one unique ready USB link already paired as this ESP32.
    pub fn prepare_usb_provision_approval(
        &self,
        hub: &Hub,
        companion: &str,
    ) -> Result<UsbProvisionApproval, String> {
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
        if state["device"]["setupSaved"] != true || state["provisioning"] == true {
            return Err(STALE.into());
        }
        let plan = UsbProvisionApproval {
            port: link.port.clone(),
            companion: companion.into(),
            state: link.state.clone(),
            fence: link.forget_fence.clone(),
            epoch: state["_usbForgetEpoch"].clone(),
            device: safe_device(&state["device"]),
            hub: hub.clone(),
            snapshot: host["snapshotToken"].clone(),
            consumed: Arc::new(AtomicBool::new(false)),
            admission: Arc::new(AtomicU8::new(PENDING)),
        };
        drop(state);
        plan.validate(&link.state)?;
        Ok(plan)
    }

    /// Queue a single provision frame. The callback is evaluated only at the
    /// worker's fresh-status, authorized write boundary.
    pub fn usb_provision_approved(
        &self,
        plan: &UsbProvisionApproval,
        authorize: FlashAuthorization,
        record: Box<dyn FnOnce() -> Result<Value, String> + Send>,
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
                return Err("USB setup approval was already used.".into());
            }
            link.send(Action::ProvisionApproved(
                plan.clone(),
                authorize,
                record,
                reply,
            ))?;
        }
        match result.recv_timeout(TIMEOUT * 3) {
            Ok(result) => result,
            Err(_) => Err(plan.cancel_wait()),
        }
    }
}

pub(super) struct ProvisionFollowup {
    pub(super) companion: String,
    pub(super) assignment: Option<Value>,
    pub(super) offer_request: String,
    pub(super) authorize: FlashAuthorization,
}

pub(super) struct PendingProvision {
    plan: UsbProvisionApproval,
    authorize: FlashAuthorization,
    record: Option<Box<dyn FnOnce() -> Result<Value, String> + Send>>,
    reply: Option<SyncSender<Result<Value, String>>>,
    nonce: String,
    at: Instant,
    write_started: bool,
    followup: Option<ProvisionFollowup>,
}

impl PendingProvision {
    pub(super) fn start(
        plan: UsbProvisionApproval,
        authorize: FlashAuthorization,
        record: Box<dyn FnOnce() -> Result<Value, String> + Send>,
        reply: SyncSender<Result<Value, String>>,
        public: &Arc<Mutex<Value>>,
        mut send: impl FnMut(&Value) -> Result<(), String>,
    ) -> Self {
        let mut pending = Self {
            plan,
            authorize,
            record: Some(record),
            reply: Some(reply),
            nonce: uuid::Uuid::new_v4().to_string(),
            at: Instant::now(),
            write_started: false,
            followup: None,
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
    pub(super) fn take_followup(&mut self) -> Option<ProvisionFollowup> {
        self.followup.take()
    }
    pub(super) fn expire(&mut self) {
        if self.at.elapsed() >= TIMEOUT {
            self.finish(Err("USB setup status readback timed out.".into()));
        }
    }
    pub(super) fn delay(&self) -> Duration {
        TIMEOUT.saturating_sub(self.at.elapsed())
    }
    pub(super) fn cancel_wait(&self) -> String {
        self.plan.cancel_wait()
    }
    pub(super) fn interrupt(&mut self) {
        self.finish(Err("Another USB operation interrupted device setup.".into()));
    }

    fn finish(&mut self, result: Result<Value, String>) {
        if let Some(reply) = self.reply.take() {
            let result = result.map_err(|error| {
                if self.write_started {
                    format!("{USB_PROVISION_OUTCOME_UNCERTAIN} {error}")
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
        let result = (|| {
            self.plan.validate(public)?;
            if fingerprint(frame) != self.plan.device_fingerprint() {
                return Err(STALE.into());
            }
            let mut invoked = false;
            let authorize = self.authorize.clone();
            let plan = self.plan.clone();
            let mut record_builder = self.record.take();
            let mut write_started = false;
            let mut followup = None;
            let admission_result = authorize(&mut || {
                if invoked {
                    return Err("USB setup was already admitted.".into());
                }
                invoked = true;
                let live = plan.fence.lock().unwrap_or_else(|p| p.into_inner());
                if !*live {
                    return Err(STALE.into());
                }
                plan.validate_state(public)?;
                plan.admission
                    .compare_exchange(PENDING, WRITING, Ordering::SeqCst, Ordering::SeqCst)
                    .map_err(|_| {
                        "USB setup approval was cancelled or already written.".to_owned()
                    })?;
                let mut record = record_builder
                    .take()
                    .ok_or("USB setup record was already built.")?(
                )?
                .as_object()
                .cloned()
                .ok_or("USB setup record must be an object.")?;
                if !matches!(
                    record["command"].as_str(),
                    Some("provision" | "provision-direct")
                ) || record["companionId"] != plan.companion
                {
                    return Err("USB setup record does not match the approved companion.".into());
                }
                let offer_request = record
                    .get("_offerRequest")
                    .and_then(Value::as_str)
                    .filter(|value| uuid::Uuid::parse_str(value).is_ok())
                    .ok_or("USB setup offer is not bound to a native request.")?
                    .to_owned();
                let assignment = record.remove("_assignment");
                record.remove("_offerRequest");
                write_started = true;
                send(&Value::Object(record))?;
                followup = Some(ProvisionFollowup {
                    companion: plan.companion.clone(),
                    assignment,
                    offer_request,
                    authorize: authorize.clone(),
                });
                let mut state = public.lock().unwrap_or_else(|p| p.into_inner());
                state["provisioning"] = json!(true);
                state["stage"] = json!("Provisioning device");
                Ok(())
            });
            self.write_started = write_started;
            self.followup = followup;
            admission_result?;
            if !invoked {
                return Err("USB setup was not admitted.".into());
            }
            Ok(
                json!({"started":true,"port":self.plan.port,"companionId":self.plan.companion,"provisioning":true}),
            )
        })();
        self.finish(result);
        true
    }
}

impl Drop for PendingProvision {
    fn drop(&mut self) {
        let _ = self.plan.admission.compare_exchange(
            PENDING,
            CANCELLED,
            Ordering::SeqCst,
            Ordering::SeqCst,
        );
        self.finish(Err(
            "USB companion disconnected before setup could be submitted.".into(),
        ));
    }
}

#[cfg(test)]
#[path = "provision_approval_tests.rs"]
mod tests;
