use super::*;
use sha2::{Digest, Sha256};

pub(crate) const CONTROLLER_LIFECYCLE_OUTCOME_UNCERTAIN: &str = "Controller lifecycle outcome is uncertain.";
const CHANGED: &str = "Controller lifecycle evidence changed. Refresh the gateway and request a new approval.";
pub(super) type Admission = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

impl Gateway {
    fn controller_lifecycle_evidence(&self, action: &str, module: Option<&str>) -> Result<Value, String> {
        if self.connection.is_none() || self.state["connected"] != true {
            return Err(CHANGED.into());
        }
        let automatic = self.automatic();
        if !automatic && self.role != Role::Can { return Err("Legacy layout changes require a physical CAN gateway.".into()); }
        if !matches!((automatic, action), (true, "enable" | "disable" | "update-profile") | (false, "register" | "unregister" | "apply"))
            || (action == "apply") != module.is_none()
            || module.is_some_and(|id| !hex_identity(id, 32))
        {
            return Err("This controller action is unavailable for the connected gateway firmware.".into());
        }
        let board = self.board.as_ref().ok_or(CHANGED)?;
        let modules = self.state["modules"].as_array().ok_or(CHANGED)?;
        let selected = module.map(|id| modules.iter().find(|m| m["id"] == id).ok_or(CHANGED)).transpose()?;
        if action == "apply" && self.state["needsApply"] != true {
            return Err("There is no pending controller layout to apply.".into());
        }
        if self.claims.values().any(|claim| claim.seen.elapsed() < self.timing.claim_timeout)
        {
            return Err("Release active configuration ownership before changing controller lifecycle.".into());
        }
        if let Some(target) = selected {
            if automatic && (target["outputOnly"] == true || self.state["layoutPending"] == true || self.state["reconnecting"] == true) {
                return Err("This device is unavailable for controller lifecycle changes.".into());
            }
            if action == "register" && target["directUsb"] == true {
                return Err("Release direct USB configuration before changing controller lifecycle.".into());
            }
            if action == "update-profile" && (target["online"] != true || target["enabled"] != true || target["profileMatch"] != false) {
                return Err("Profile updates require an enabled, online device.".into());
            }
            if action == "register" && target["online"] != true {
                return Err("Reconnect the device before registering its pending controller.".into());
            }
        }
        let roster: Vec<_> = modules.iter().map(|m| json!({
            "id":m["id"],"name":m["name"],"online":m["online"],"boot":m["boot"],
            "node":m["node"],"lease":m["lease"],"sourceNode":m["sourceNode"],
            "configurationGeneration":m["configurationGeneration"],"directUsb":m["directUsb"],
            "enabled":m["enabled"],"published":m["published"],"descriptorIndex":m["descriptorIndex"],
            "reportId":m["reportId"],"profile":m["profile"],"profileMatch":m["profileMatch"],
            "buttonCount":m["buttonCount"],"axisCount":m["axisCount"],"hatCount":m["hatCount"],"outputOnly":m["outputOnly"],
            "publicationSlot":m["publicationSlot"],"configuredEnabled":m["configuredEnabled"],
            "publicationReportId":m["publicationReportId"],"configuredDescriptorIndex":m["configuredDescriptorIndex"],
            "activeSlot":m["activeSlot"],"pendingSlot":m["pendingSlot"],"pendingProfileMatch":m["pendingProfileMatch"]
        })).collect();
        let identity = json!([action,module,self.connection_incarnation,board.uid,board.info.path,
            self.state["protocolVersion"],self.state["firmwareVersion"],self.state["lifecycle"],self.state["epoch"],
            self.state["activeGeneration"],self.state["pendingGeneration"],self.state["controllerPublicationOverride"],
            self.state["layoutPending"],self.state["layoutError"],self.state["needsApply"],roster,
            module.and_then(|id| self.configs.get(id)),module.and_then(|id| self.active_configs.get(id))]);
        let bytes = serde_json::to_vec(&identity).map_err(|_| "Cannot encode controller lifecycle evidence.")?;
        Ok(json!({"action":action,"moduleId":module,"automatic":automatic,"needsApply":self.state["needsApply"],
            "modules":roster,"expectedStateHash":format!("sha256:{:x}",Sha256::digest(bytes))}))
    }

    pub(super) fn check_controller_lifecycle_evidence(&self, action: &str, module: Option<&str>, hash: &str) -> Result<(), String> {
        let evidence = self.controller_lifecycle_evidence(action, module).map_err(|error| format!("{CHANGED} {error}"))?;
        if evidence["expectedStateHash"] != hash { return Err(CHANGED.into()); }
        Ok(())
    }

    pub(super) fn prepare_controller_lifecycle(&mut self, action: &str, module: Option<&str>) -> Result<Value, String> {
        if self.automatic() { self.automatic_snapshot()?; }
        else { self.exchange("snapshot", self.timing.command)?; }
        self.controller_lifecycle_evidence(action, module)
    }

    pub(super) fn apply_controller_lifecycle(&mut self, action: &str, module: Option<&str>, hash: &str, admit: Admission) -> Result<Value, String> {
        let written = Arc::new(AtomicBool::new(false));
        let sent = written.clone();
        let admission: Admission = Arc::new(move || { admit()?; sent.store(true, Ordering::Release); Ok(()) });
        let result = (|| -> Result<(), String> {
            if action == "apply" && module.is_none() { return self.apply_checked(Some((hash, admission))); }
            if self.automatic() {
                return self.change_controller_checked(action,module.ok_or(CHANGED)?,None,Some((hash,admission)));
            }
            self.exchange("snapshot", self.timing.command)?;
            self.check_controller_lifecycle_evidence(action, module, hash)?;
            let id = module.ok_or(CHANGED)?;
            admission()?;
            let acknowledgement = self.exchange(&format!("{action} {id}"), self.timing.command);
            // A missing acknowledgement can be reconciled only while the same
            // session remains readable. Never repeat a pending registry write.
            if acknowledgement.is_err() && self.connection.is_none() { return acknowledgement; }
            self.exchange("snapshot", self.timing.command)?;
            let target = self.state["modules"].as_array().ok_or(CHANGED)?.iter().find(|m| m["id"] == id).ok_or(CHANGED)?;
            let verified = match action {
                "register" => target["pendingSlot"].as_i64().is_some_and(|slot| slot >= 0) && target["pendingProfileMatch"] == true,
                "unregister" => target["pendingSlot"] == -1,
                _ => false,
            };
            if verified { Ok(()) } else { Err("The requested pending controller layout was not verified. Refresh before retrying.".into()) }
        })();
        match result {
            Ok(()) => Ok(self.decorated(None)),
            // exchange_guarded checks this native fence before touching the
            // transport, so it remains a stale review even after admission.
            Err(error) if error == PUBLICATION_EVIDENCE_CHANGED => Err(CHANGED.into()),
            Err(error) if written.load(Ordering::Acquire) => Err(format!("{CONTROLLER_LIFECYCLE_OUTCOME_UNCERTAIN} {error} Read the gateway state before retrying.")),
            Err(error) => Err(error),
        }
    }
}

impl Stm32Service {
    pub(crate) fn prepare_controller_lifecycle(&self, action: &str, module: Option<&str>) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) { return Err(CLOSED.into()); }
        let (sender, receiver) = mpsc::channel();
        self.sender.try_send(Message::PrepareControllerLifecycle(action.into(),module.map(str::to_owned),sender))
            .map_err(|error| match error { mpsc::TrySendError::Full(_) => "CAN gateway is busy; wait for the current request.".to_owned(), mpsc::TrySendError::Disconnected(_) => CLOSED.to_owned() })?;
        receiver.recv().map_err(|_| CLOSED.to_owned())?
    }

    pub(crate) fn apply_controller_lifecycle(&self, action: &str, module: Option<&str>, expected_hash: &str, admit: Admission) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) { return Err(CLOSED.into()); }
        let (sender, receiver) = mpsc::channel();
        self.sender.try_send(Message::ApplyControllerLifecycle(action.into(),module.map(str::to_owned),expected_hash.into(),admit,sender))
            .map_err(|error| match error { mpsc::TrySendError::Full(_) => "CAN gateway is busy; wait for the current request.".to_owned(), mpsc::TrySendError::Disconnected(_) => CLOSED.to_owned() })?;
        receiver.recv().map_err(|_| format!("{CONTROLLER_LIFECYCLE_OUTCOME_UNCERTAIN} Read the gateway state before retrying."))?
    }
}
