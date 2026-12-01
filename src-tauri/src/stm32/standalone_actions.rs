//! Protected standalone action observation and effects. Returned data is a bounded projection,
//! never a device envelope or an endpoint lease capability.
use super::*;
use sha2::{Digest, Sha256};

const CHANGED: &str = "The device action route or catalogue changed. Discover its actions again.";

fn catalogue(cache: &Value) -> Result<Value, String> {
    if cache["status"] == "unsupported" {
        return Ok(json!({"status":"unsupported","catalogueRevision":null,"actions":[],"ownership":null,"states":[]}));
    }
    if cache["status"] != "ready" { return Err("The action observation is unavailable. Discover its actions again.".into()); }
    let actions = cache["actions"].as_array().ok_or(crate::actions::INVALID)?;
    if actions.len() > crate::actions::MAX_ACTIONS { return Err(crate::actions::INVALID.into()); }
    for action in actions { crate::actions::descriptor(action)?; }
    let actions = crate::actions::standalone_descriptors(&cache["actions"]);
    let ownership = if cache["ownership"].is_null() { Value::Null }
        else { crate::output_leases::capability(&cache["ownership"])? };
    let states = crate::actions::standalone_states(&cache["states"]);
    Ok(json!({"status":"ready","catalogueRevision":cache["catalogueRevision"],"actions":actions,"ownership":ownership,"states":states}))
}

fn fingerprint(route: &Value, data: &Value) -> Result<String, String> {
    let bytes = serde_json::to_vec(&json!([route,data["status"],data["catalogueRevision"],data["actions"],data["ownership"]]))
        .map_err(|_| "Cannot encode device action evidence.")?;
    Ok(format!("sha256:{:x}",Sha256::digest(bytes)))
}

impl Gateway {
    pub(super) fn standalone_action_invoke(&mut self,module:&str,invocation:&crate::actions::StandaloneInvocation,
        admit:crate::actions::StandaloneAdmission,
    )->Result<Value,String> {
        let observed=self.standalone_action_read(module,Some((&invocation.expected_route_hash,invocation.catalogue_revision)))?;
        let before=self.standalone_action_route(module)?;
        let written=Arc::new(AtomicBool::new(false));
        let sent=written.clone();
        let admission:crate::actions::StandaloneAdmission=Arc::new(move||{admit()?;sent.store(true,Ordering::Release);Ok(())});
        let result=(||->Result<Value,String>{
            self.action_request_checked(module,"action_invoke",&json!({"boot":observed["boot"],
                "catalogueRevision":invocation.catalogue_revision,"actionId":invocation.action_id,"values":invocation.values}),Some(admission))?;
            self.exchange("snapshot",self.timing.command)?;
            if before!=self.standalone_action_route(module)? {return Err(CHANGED.into());}
            let cache=self.actions.get(module).ok_or(CHANGED)?;
            let data=catalogue(&cache.value)?;
            if fingerprint(&before,&data)?!=invocation.expected_route_hash {return Err(CHANGED.into());}
            let applied=data["states"].as_array().ok_or(crate::actions::INVALID)?.iter()
                .find(|state|state["id"]==invocation.action_id).ok_or(crate::actions::INVALID)?;
            Ok(json!({"actionId":invocation.action_id,"values":applied["values"],
                "catalogueRevision":invocation.catalogue_revision,"boot":observed["boot"]}))
        })();
        match result {
            Err(error) if error==PUBLICATION_EVIDENCE_CHANGED=>Err(CHANGED.into()),
            Err(error) if error == crate::actions::STANDALONE_OUTPUT_OWNED
                || error == crate::actions::STANDALONE_CATALOGUE_CHANGED => Err(error),
            Err(error) if written.load(Ordering::Acquire)=>Err(format!("{} {error} Read the device state before retrying.",crate::actions::STANDALONE_OUTCOME_UNCERTAIN)),
            result=>result,
        }
    }

    fn standalone_action_route(&self, module: &str) -> Result<Value,String> {
        let route = action_route(&self.state,module).ok_or(CHANGED)?;
        let board = self.board.as_ref().ok_or(CHANGED)?;
        if self.connection.is_none() || self.state["connected"] != true || self.state["canProtocol"] != 3 { return Err(CHANGED.into()); }
        Ok(json!([module,self.connection_incarnation,board.uid,board.info.path,self.state["backend"],
            self.state["firmwareVersion"],route,configuration_generation(&self.state,module)]))
    }

    pub(super) fn standalone_action_read(&mut self, module: &str, expected: Option<(&str,u64)>) -> Result<Value,String> {
        if !hex_identity(module,32) { return Err("Module identity must be 32 hexadecimal digits.".into()); }
        self.exchange("snapshot",self.timing.command)?;
        let before = self.standalone_action_route(module)?;
        if let Some((hash,revision)) = expected {
            let cached = self.actions.get(module).ok_or(CHANGED)?;
            if cached.route != action_route(&self.state,module).ok_or(CHANGED)?
                || cached.value["configurationGeneration"] != configuration_generation(&self.state,module)
                || cached.value["status"] != "ready" || cached.value["catalogueRevision"] != revision
                || fingerprint(&before,&catalogue(&cached.value)?)? != hash
            { return Err(CHANGED.into()); }
        }
        // Discovery also reads current state. Refresh descriptors on state reads
        // so a same-revision catalogue replacement cannot reuse an old review.
        let read = self.action_request(module,"action_describe",&json!({}));
        let cache = self.actions.get(module).ok_or(CHANGED)?;
        if let Err(error) = read {
            if cache.value["status"] != "unsupported" { return Err(error); }
        }
        let mut data = catalogue(&cache.value)?;
        self.exchange("snapshot",self.timing.command)?;
        let after = self.standalone_action_route(module)?;
        if before != after { return Err(CHANGED.into()); }
        let hash = fingerprint(&after,&data)?;
        if let Some((expected_hash,revision)) = expected {
            if hash != expected_hash || data["catalogueRevision"] != revision { return Err(CHANGED.into()); }
        }
        data["expectedRouteHash"] = json!(hash);
        data["boot"] = action_route(&self.state,module).ok_or(CHANGED)?[3].clone();
        Ok(data)
    }
}

impl Stm32Service {
    pub(crate) fn standalone_action_invoke(&self,module:&str,invocation:&crate::actions::StandaloneInvocation,
        admit:crate::actions::StandaloneAdmission,
    )->Result<Value,String> {
        if self.closed.load(Ordering::Acquire) {return Err(CLOSED.into());}
        let (sender,receiver)=mpsc::channel();
        self.sender.try_send(Message::StandaloneActionInvoke(module.into(),invocation.clone(),admit,sender))
            .map_err(|error|match error {mpsc::TrySendError::Full(_)=>"CAN gateway is busy; wait for the current request.".to_owned(),mpsc::TrySendError::Disconnected(_)=>CLOSED.to_owned()})?;
        receiver.recv().map_err(|_|format!("{} Read the device state before retrying.",crate::actions::STANDALONE_OUTCOME_UNCERTAIN))?
    }

    pub(crate) fn standalone_action_read(&self, module: &str, expected: Option<(&str,u64)>) -> Result<Value,String> {
        if self.closed.load(Ordering::Acquire) { return Err(CLOSED.into()); }
        let (sender,receiver) = mpsc::channel();
        self.sender.try_send(Message::StandaloneActionRead(module.into(),expected.map(|(hash,revision)|(hash.into(),revision)),sender))
            .map_err(|error|match error { mpsc::TrySendError::Full(_)=>"CAN gateway is busy; wait for the current request.".to_owned(),mpsc::TrySendError::Disconnected(_)=>CLOSED.to_owned() })?;
        receiver.recv().map_err(|_|CLOSED.to_owned())?
    }
}
