use super::*;
use sha2::{Digest, Sha256};

pub(crate) const MODULE_FORGET_OUTCOME_UNCERTAIN: &str = "Gateway module removal outcome is uncertain.";
pub(super) const CHANGED: &str = "Gateway module removal evidence changed. Refresh the gateway and request a new approval.";
type Admission = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

impl Gateway {
    pub(super) fn module_forget_evidence(&self, id: &str) -> Result<Value, String> {
        if self.role != Role::Can || !self.automatic() || !hex_identity(id, 32)
            || self.connection.is_none() || self.state["connected"] != true
        {
            return Err(CHANGED.into());
        }
        let board = self.board.as_ref().ok_or(CHANGED)?;
        let modules = self.state["modules"].as_array().ok_or(CHANGED)?;
        let target = modules.iter().find(|module| module["id"] == id).ok_or(CHANGED)?;
        if target["online"] != false {
            return Err("Disconnect the CAN device before removing its remembered identity.".into());
        }
        if target["directUsb"] != false || self.claims.get(id).is_some_and(|claim| claim.seen.elapsed() < self.timing.claim_timeout) {
            return Err("Release direct USB and active configuration ownership before removing this module.".into());
        }
        let roster: Vec<_> = modules.iter().map(|module| json!([
            module["id"],module["online"],module["boot"],module["node"],module["lease"],
            module["sourceNode"],module["configurationGeneration"],module["directUsb"],
            module["enabled"],module["published"],module["descriptorIndex"],module["reportId"],
            module["profile"],module["profileMatch"]
        ])).collect();
        let bytes = serde_json::to_vec(&json!([
            self.connection_incarnation,board.uid,board.info.path,self.state["epoch"],
            self.state["layoutPending"],self.state["layoutError"],roster,
            self.configs.get(id),self.active_configs.get(id)
        ])).map_err(|_| "Cannot encode gateway module removal evidence.")?;
        let fingerprint = |value: Value| -> Result<String, String> {
            let bytes = serde_json::to_vec(&value).map_err(|_| "Cannot encode gateway module removal evidence.")?;
            Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
        };
        let batch_context = fingerprint(json!([
            self.connection_incarnation,board.uid,board.info.path,self.state["epoch"],
            self.state["layoutPending"],self.state["layoutError"]
        ]))?;
        let batch_roster = modules.iter().zip(&roster).map(|(module, row)| {
            Ok(json!({"moduleId":module["id"],"fingerprint":fingerprint(json!([
                row,self.configs.get(module["id"].as_str().ok_or(CHANGED)?),
                self.active_configs.get(module["id"].as_str().ok_or(CHANGED)?)
            ]))?}))
        }).collect::<Result<Vec<_>, String>>()?;
        let batch_target = fingerprint(json!([self.configs.get(id),self.active_configs.get(id)]))?;
        // The worker CAS must also fence unrelated module configuration edits
        // occurring after the batch proof was checked by the manager.
        let roster_hash = fingerprint(json!([bytes,batch_roster]))?;
        Ok(json!({"moduleId":id,"name":target["name"],"online":false,"boot":target["boot"],
            "batchContextHash":batch_context,"batchRoster":batch_roster,"batchTargetHash":batch_target,
            "expectedRosterHash":roster_hash}))
    }

    pub(super) fn prepare_module_forget(&mut self, id: &str) -> Result<Value, String> {
        if self.role != Role::Can || !self.automatic() || !hex_identity(id, 32) {
            return Err("This gateway does not support protected remembered module removal.".into());
        }
        self.automatic_snapshot()?;
        self.module_forget_evidence(id)
    }

    pub(super) fn apply_module_forget(&mut self, id: &str, expected: &str, admit: Admission) -> Result<Value, String> {
        let written = Arc::new(AtomicBool::new(false));
        let sent = written.clone();
        let admission = Arc::new(move || { admit()?; sent.store(true, Ordering::Release); Ok(()) });
        let result = self.change_controller_checked("forget", id, None, Some((expected, admission)));
        match result {
            Ok(()) => Ok(self.decorated(None)),
            Err(error) if written.load(Ordering::Acquire) => Err(format!("{MODULE_FORGET_OUTCOME_UNCERTAIN} {error} Read the gateway roster before retrying.")),
            Err(error) => Err(error),
        }
    }
}

impl Stm32Service {
    pub(crate) fn prepare_module_forget(&self, module: &str) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) { return Err(CLOSED.into()); }
        let (sender, receiver) = mpsc::channel();
        self.sender.try_send(Message::PrepareModuleForget(module.into(),sender)).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "CAN gateway is busy; wait for the current request.".to_owned(),
            mpsc::TrySendError::Disconnected(_) => CLOSED.to_owned(),
        })?;
        receiver.recv().map_err(|_| CLOSED.to_owned())?
    }

    pub(crate) fn apply_module_forget(&self, module: &str, expected_hash: &str, admit: Admission) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) { return Err(CLOSED.into()); }
        let (sender, receiver) = mpsc::channel();
        self.sender.try_send(Message::ApplyModuleForget(module.into(),expected_hash.into(),admit,sender)).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "CAN gateway is busy; wait for the current request.".to_owned(),
            mpsc::TrySendError::Disconnected(_) => CLOSED.to_owned(),
        })?;
        receiver.recv().map_err(|_| format!("{MODULE_FORGET_OUTCOME_UNCERTAIN} Read the gateway roster before retrying."))?
    }
}
