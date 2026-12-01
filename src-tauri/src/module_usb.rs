//! A standalone USB module owns one long-lived CDC worker. Observations never
//! claim configuration or outputs. USB has no mutation replay/correlation cache.
use crate::{
    module_console::{self, actor::StreamConsole, Reply, ReplyKind, UsbIdentity},
    transport::{Factory, NativeFactory, PortInfo},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

pub(crate) use crate::module_console::{candidate, candidate_for_explicit};
const CLOSED: &str = "USB module service has stopped.";
pub(crate) mod stream;
mod input_binding;
mod metadata_binding;
mod metadata_control;
mod recovery;
mod configuration_approval;
mod standalone_actions;
pub(crate) use configuration_approval::UsbConfigurationApproval;
pub(crate) const USB_CONFIGURATION_OUTCOME_UNCERTAIN: &str = "The USB configuration command outcome is uncertain. Read the current draft and applied settings before making another change.";
pub(crate) use crate::transport::notifications::recovery::RecoverySource;
const STALE: &str =
    "The USB module route changed; refresh the device and establish a fresh session.";
const UNKNOWN_CONFIG: &str = "The USB configuration reply was lost. Read active and saved settings before another explicit change; the write was not repeated.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct UsbRouteToken {
    pub module_id: String,
    pub serial: String,
    pub connection_generation: u64,
    pub boot: u32,
    pub configuration_generation: u32,
}
#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct UsbSnapshot {
    pub connected: bool,
    pub port: Option<String>,
    pub identity: Option<UsbIdentity>,
    pub route: Option<UsbRouteToken>,
    /// Always active settings. Writer draft data has a distinct field.
    pub config: Option<Value>,
    pub draft: Option<Value>,
    pub actions: Option<Value>,
    pub events: Option<Value>,
    pub claimed_by: Option<String>,
    pub observed_at_ms: Option<u64>,
    pub error: Option<String>,
}
#[derive(Clone)]
pub(crate) enum ConfigChange {
    Apply { config: Value, save: bool },
    Save,
    Discard,
    Reset,
}
/// Ownership tokens are input-only capabilities: no Debug/Serialize and no
/// request or raw response is retained in public snapshots or error messages.
#[derive(Clone)]
pub(crate) enum ActionRequest {
    Describe,
    State,
    Invoke {
        catalogue_revision: u32,
        action_id: String,
        values: Vec<Value>,
    },
    Ownership {
        offset: u32,
    },
    ClaimCurrent {
        catalogue_revision:u32,
        action_id:String,
        token:String,
        ttl_ms:u32,
    },
    Claim {
        catalogue_revision: u32,
        action_id: String,
        values: Vec<Value>,
        token: String,
        ttl_ms: u32,
    },
    Renew {
        token: String,
        lease_id: u32,
        ttl_ms: u32,
    },
    Release {
        token: String,
        lease_id: u32,
    },
    InvokeOwned {
        catalogue_revision: u32,
        action_id: String,
        values: Vec<Value>,
        token: String,
        lease_id: u32,
    },
}
#[derive(Clone)]
pub(crate) enum UsbRequest {
    Connect {
        port: PortInfo,
    },
    /// Explicit operator selection permits generic OS labels; role and UID are verified.
    ConnectExplicit {
        port: PortInfo,
    },
    Refresh,
    Disconnect,
    ConfigRead {
        route: UsbRouteToken,
    },
    Claim {
        route: UsbRouteToken,
        client_id: String,
    },
    Release {
        route: UsbRouteToken,
        client_id: String,
    },
    ConfigChange {
        route: UsbRouteToken,
        client_id: String,
        change: ConfigChange,
    },
    Action {
        route: UsbRouteToken,
        action: ActionRequest,
    },
    EventsState {
        route: UsbRouteToken,
    },
    EventsRead {
        route: UsbRouteToken,
        stream: u32,
        after: u32,
    },
}
#[derive(Clone)]
struct Timing {
    read: Duration,
    command: Duration,
    reconnect: Duration,
    settle: Duration,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            read: Duration::from_millis(25),
            command: Duration::from_secs(3),
            reconnect: Duration::from_secs(10),
            settle: Duration::from_millis(350),
        }
    }
}
struct Writer {
    claim: uuid::Uuid,
    client: String,
    owner: u32,
    route: UsbRouteToken,
    revision:u32,
}
struct Worker {
    instance: uuid::Uuid,
    factory: Box<dyn Factory>,
    console: Option<StreamConsole>,
    inputs:Arc<input_binding::Inputs>,
    binding:Option<input_binding::Binding>,
    io_cancel:Arc<Mutex<Option<Arc<dyn crate::transport::duplex::CancelIo>>>>,
    wake:Arc<osg_streams::NativeWake>,
    metadata:Arc<Mutex<Option<Arc<metadata_binding::Capture>>>>,
    metadata_observed:u64,
    config_revision:u32,
    snapshot: UsbSnapshot,
    generation: u64,
    explicit: bool,
    writer: Option<Writer>,
    baseline: Option<(UsbRouteToken, u32, u32)>,
    timing: Timing,
    cancel: Arc<AtomicBool>,
    recovery: Option<RecoverySource>,
}
impl Worker {
    fn new(factory: Box<dyn Factory>, timing: Timing, cancel: Arc<AtomicBool>) -> Self {
        Self {
            instance: uuid::Uuid::new_v4(),
            factory,
            timing,
            cancel,
            recovery: None,
            console: None,
            inputs:Arc::default(),binding:None,io_cancel:Arc::default(),
            wake:Arc::default(),metadata:Arc::default(),metadata_observed:0,config_revision:0,
            snapshot: UsbSnapshot::default(),
            generation: ((uuid::Uuid::new_v4().as_u128() as u64) & ((1u64 << 52) - 1)).max(1),
            explicit: false,
            writer: None,
            baseline: None,
        }
    }
    fn close(&mut self) {
        self.metadata.lock().unwrap_or_else(|p|p.into_inner()).take();
        self.metadata_observed=0;self.config_revision=0;
        self.binding.take();
        self.io_cancel.lock().unwrap_or_else(|p|p.into_inner()).take();
        self.console = None; // Dropping DTR invalidates USB-scoped firmware access.
        self.writer = None;
        self.baseline = None;
        self.snapshot.connected = false;
        self.snapshot.route = None;
        self.snapshot.draft = None;
        self.snapshot.claimed_by = None;
        self.snapshot.events = None;
        if let Some(actions) = &mut self.snapshot.actions {
            actions["status"] = json!("uncertain");
            actions["states"] = json!([]);
            actions.as_object_mut().map(|v| {
                v.remove("lastLease");
                v.remove("ownershipPage");
            });
        }
    }
    fn exchange(&mut self, command: &str, kind: ReplyKind) -> Result<Reply, String> {
        let result = self
            .console
            .as_mut()
            .ok_or("Connect the standalone USB module first.")?
            .exchange(command, kind, Instant::now() + self.timing.command);
        if result.is_err() {
            self.close();
        }
        result
    }
    fn text(&mut self, command: &str) -> Result<String, String> {
        match self.exchange(command, ReplyKind::Text)? {
            Reply::Text(value) => Ok(value),
            _ => unreachable!(),
        }
    }
    fn config_command(&mut self, child: &str) -> Result<Value, String> {
        self.config_command_admitted(child, None)
    }
    fn config_command_admitted(&mut self, child: &str, admit: Option<&dyn Fn() -> Result<(), String>>) -> Result<Value, String> {
        self.metadata_updates()?;
        let read=matches!(child, "get"|"get_active");
        let claiming=child.starts_with("claim ");
        let expected=if read{None}else if claiming{Some(self.config_revision)}else{
            Some(self.writer.as_ref().ok_or("Start a fresh USB setup claim before changing configuration.")?.revision)
        };
        let command=match expected{Some(revision)=>format!("config if_revision {revision} {child}"),None=>format!("config {child}")};
        if let Some(admit) = admit { admit()?; }
        let Reply::Config { error, snapshot } =
            self.exchange(&command, ReplyKind::Config)?
        else {
            unreachable!()
        };
        let revision=Self::configuration_revision(&snapshot)?;
        let unexpected_commit=error.is_none() && expected.is_some_and(|prior|prior.checked_add(1)!=Some(revision));
        if read && revision>self.config_revision || unexpected_commit
            || error.is_some() && expected.is_some_and(|prior|revision!=prior) {
            self.writer=None;self.snapshot.claimed_by=None;self.snapshot.draft=None;
        }
        self.accept_config(&snapshot,error.is_none())?;
        if error.is_none() && !claiming && !read {
            if let Some(writer)=&mut self.writer{writer.revision=revision;}
        }
        self.metadata_updates()?;
        if unexpected_commit{return Err("USB configuration did not confirm the guarded commit revision; establish a fresh claim.".into());}
        if Self::configuration_revision(&snapshot)?<self.config_revision {
            return Err("USB configuration changed after the command reply; establish a fresh editing claim.".into());
        }
        if let Some(error) = error {
            return Err(format!("The USB module rejected configuration: {error}"));
        }
        Ok(snapshot)
    }
    fn accept_config(&mut self, config: &Value,allow_draft:bool) -> Result<(), String> {
        module_console::validate_config(config)?;
        let revision=Self::configuration_revision(config)?;
        if revision<self.config_revision {return Err("USB configuration reply is older than committed source metadata.".into());}
        if config["revisionExhausted"]!=false {self.close();return Err("USB configuration metadata is exhausted.".into());}
        self.config_revision=revision;
        let generation = config["generation"].as_u64().unwrap() as u32;
        if let Some(route) = &mut self.snapshot.route {
            if route.configuration_generation != generation {
                route.configuration_generation = generation;
                self.snapshot.actions = None;
                self.snapshot.events = None;
                self.baseline = None;
                self.writer = None;
                self.snapshot.claimed_by = None;
            }
        }
        if config["view"] == "active" || config["dirty"] == false && config["pendingApply"] == false
        {
            let mut active = config.clone();
            active["view"] = json!("active");
            self.snapshot.config = Some(active);
            if let Some(identity) = &mut self.snapshot.identity {
                identity.profile = config["config"]["name"]
                    .as_str()
                    .unwrap_or(&identity.profile)
                    .to_owned();
                identity.button_count = config["layout"]["buttons"].as_u64().unwrap_or(0) as u32;
                identity.axis_count = config["layout"]["axes"].as_u64().unwrap_or(0) as u32;
                identity.hat_count = config["layout"]["hats"].as_u64().unwrap_or(0) as u32;
            }
        }
        if config["view"] == "draft" && allow_draft {
            self.snapshot.draft = Some(config.clone());
        }
        if let Some(active)=&mut self.snapshot.config {
            for field in ["revision","revisionExhausted","savedGeneration","owner","claimExpiresMs","dirty","pendingApply"]{
                active[field]=config[field].clone();
            }
        }
        if self
            .writer
            .as_ref()
            .is_some_and(|writer| config["owner"].as_u64() != Some(writer.owner as u64))
        {
            self.writer = None;
            self.snapshot.claimed_by = None;
            self.snapshot.draft = None;
        }
        self.snapshot.observed_at_ms = Some(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis()
                .min(u64::MAX as u128) as u64,
        );
        Ok(())
    }
    fn status(&mut self) -> Result<module_console::ModuleStatus, String> {
        let line = self.text("can status")?;
        let status = module_console::status(&line).inspect_err(|_| self.close())?;
        if self
            .snapshot
            .route
            .as_ref()
            .is_some_and(|route| route.boot != status.boot)
        {
            self.close();
            return Err(STALE.into());
        }
        Ok(status)
    }
    fn connect(&mut self, requested: &PortInfo, explicit: bool) -> Result<(), String> {
        let eligible = if explicit {
            candidate_for_explicit
        } else {
            candidate
        };
        if !eligible(requested) {
            return Err("Select a compatible standalone OpenSimGear USB module.".into());
        }
        if self.snapshot.identity.as_ref().is_some_and(|identity| {
            requested
                .serial_number
                .as_deref()
                .and_then(module_console::serial)
                .as_deref()
                != Some(&identity.serial)
        }) {
            return Err(
                "This USB service is bound to another physical module; create a separate service."
                    .into(),
            );
        }
        let ports: Vec<_> = self
            .factory
            .ports()?
            .into_iter()
            .filter(|port| {
                eligible(port)
                    && port.path == requested.path
                    && port
                        .serial_number
                        .as_deref()
                        .and_then(module_console::serial)
                        == requested
                            .serial_number
                            .as_deref()
                            .and_then(module_console::serial)
            })
            .collect();
        if ports.len() != 1 {
            return Err("The selected USB module port is missing or ambiguous.".into());
        }
        let port = &ports[0];
        if self.snapshot.connected
            && self.snapshot.port.as_deref() == Some(&port.path)
            && self.snapshot.identity.as_ref().is_some_and(|id| {
                Some(id.serial.clone())
                    == port
                        .serial_number
                        .as_deref()
                        .and_then(module_console::serial)
            })
        {
            self.refresh()?;
            self.explicit = explicit;
            return Ok(());
        }
        self.close();
        self.binding=Some(input_binding::Binding::new(self.inputs.clone()));
        let parts=self.factory.open_duplex(port)?;
        let raw_cancel=parts.cancel.clone();
        self.metadata=Arc::default();
        let console=StreamConsole::new(parts,self.metadata_sink(self.binding.as_ref().unwrap().sink()))?;
        *self.io_cancel.lock().unwrap_or_else(|p|p.into_inner())=Some(console.cancel_handle());
        self.console=Some(console);
        let result = (|| {
            let identity = module_console::identity(&self.text("info")?, port)?;
            let status = module_console::status(&self.text("can status")?)?;
            let config = self.config_command("get_active")?;
            if config["view"] != "active"
                || config["valid"] != true
                || config["layout"]["buttons"] != identity.button_count
                || config["layout"]["axes"] != identity.axis_count
                || config["layout"]["hats"] != identity.hat_count
            {
                return Err("USB module identity and active layout disagree.".into());
            }
            self.generation = self
                .generation
                .checked_add(1)
                .filter(|g| *g <= 9_007_199_254_740_991)
                .ok_or("USB connection generation is exhausted.")?;
            self.snapshot.identity = Some(identity.clone());
            self.snapshot.port = Some(port.path.clone());
            self.snapshot.route = Some(UsbRouteToken {
                module_id: identity.module_id,
                serial: identity.serial,
                boot: status.boot,
                connection_generation: self.generation,
                configuration_generation: config["generation"].as_u64().unwrap() as u32,
            });
            self.snapshot.connected = true;
            self.explicit = explicit;
            self.console.as_mut().unwrap().finish_handshake();
            self.start_metadata(status.boot,raw_cancel)?;
            // The ordered unsubscribe ACK fences any previous subscriber's
            // queued frames before binding this verified connection/route.
            let stopped=self.exchange("events unsubscribe",ReplyKind::Json)?;
            match stopped {
                Reply::Json(value) if value["ok"]==true&&value["streaming"]==false=>{
                    let capture=self.binding.as_ref().unwrap().install(self.snapshot.route.clone().unwrap())?;
                    match self.exchange("events subscribe",ReplyKind::Json)? {
                        Reply::Json(value) if value["ok"]==true&&value["streaming"]==true=>{},
                        _=>capture.accept(module_console::actor::Input::Lost("The module rejected native input streaming.".into())),
                    }
                },
                _=>{let capture=self.binding.as_ref().unwrap().install(self.snapshot.route.clone().unwrap())?;
                    capture.accept(module_console::actor::Input::Lost("Update the module firmware to enable native input streaming.".into()));},
            }
            self.snapshot.error = None;
            Ok(())
        })();
        if result.is_err() {
            self.close();
        }
        result
    }
    fn refresh(&mut self) -> Result<(), String> {
        self.status()?;
        let active = self.config_command("get_active")?;
        if active["view"] != "active" || active["valid"] != true {
            self.close();
            return Err("USB module did not return active settings.".into());
        }
        self.snapshot.error = None;
        Ok(())
    }
    fn guard(&mut self, expected: &UsbRouteToken) -> Result<(), String> {
        self.metadata_updates()?;
        if !self.snapshot.connected || self.snapshot.route.as_ref() != Some(expected) {
            return Err(STALE.into());
        }
        Ok(())
    }
    fn writer(&self, route: &UsbRouteToken, client: &str) -> Result<u32, String> {
        self.writer
            .as_ref()
            .filter(|writer| writer.client == client && writer.route == *route)
            .map(|writer| writer.owner)
            .ok_or_else(|| "Start a fresh USB setup claim before changing configuration.".into())
    }
    fn claim(&mut self, route: &UsbRouteToken, client: &str) -> Result<(), String> {
        if !crate::protocol::identifier(client, 1, 80) {
            return Err("Invalid USB setup client identity.".into());
        }
        self.guard(route)?;
        if self
            .writer
            .as_ref()
            .is_some_and(|writer| writer.client != client)
        {
            return Err("Another Cockpit session owns this USB module.".into());
        }
        let owner = crate::runtime::owner(client);
        let snapshot = self.config_command(&format!("claim {owner}"))?;
        if snapshot["owner"].as_u64() != Some(owner as u64) {
            return Err("The USB module did not grant the writer claim.".into());
        }
        self.writer = Some(Writer {
            claim: uuid::Uuid::new_v4(),
            client: client.into(),
            owner,
            route: route.clone(),
            revision:Self::configuration_revision(&snapshot)?,
        });
        self.snapshot.claimed_by = Some(client.into());
        Ok(())
    }
    fn wait(&self, duration: Duration) -> Result<(), String> {
        let end = Instant::now() + duration;
        loop {
            let observed = self.wake.observed();
            if self.cancel.load(Ordering::Acquire) {
                return Err(CLOSED.into());
            }
            let remaining = end.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            self.wake.wait(observed, remaining);
        }
    }
    fn change(
        &mut self,
        route: &UsbRouteToken,
        client: &str,
        change: ConfigChange,
    ) -> Result<(), String> {
        self.guard(route)?;
        let owner = self.writer(route, client)?;
        match change {
            ConfigChange::Discard | ConfigChange::Reset => {
                let verb = if matches!(change, ConfigChange::Discard) {
                    "discard"
                } else {
                    "reset"
                };
                self.config_command(&format!("{verb} {owner}"))?;
                Ok(())
            }
            ConfigChange::Save => {
                let expected = self
                    .snapshot
                    .config
                    .as_ref()
                    .ok_or("Read active settings first.")?["config"]
                    .clone();
                match self.config_command(&format!("save {owner}")) {
                    Ok(reply) => {
                        if reply["generation"] != reply["savedGeneration"] {
                            return Err("USB module did not confirm saved settings.".into());
                        }
                        match self.refresh() {
                            Ok(()) => {
                                let active = self.snapshot.config.as_ref().unwrap();
                                if active["config"] != expected
                                    || active["generation"] != active["savedGeneration"]
                                {
                                    return Err(
                                        "USB active settings readback did not confirm the save."
                                            .into(),
                                    );
                                }
                                Ok(())
                            }
                            Err(_) if self.console.is_none() => {
                                self.reconcile(route, &expected, true, false)
                            }
                            Err(error) => Err(error),
                        }
                    }
                    Err(_) if self.console.is_none() => {
                        self.reconcile(route, &expected, true, false)
                    }
                    Err(error) => Err(error),
                }
            }
            ConfigChange::Apply { config, save } => {
                if route.configuration_generation == u32::MAX {
                    return Err("USB configuration generation is exhausted.".into());
                }
                let commands = crate::runtime::commands(&config, owner)?;
                for child in commands {
                    self.guard(route)?;self.writer(route,client)?;
                    self.config_command(&child)?;
                }
                if self
                    .snapshot
                    .draft
                    .as_ref()
                    .is_none_or(|draft| draft["valid"] != true || draft["config"] != config)
                {
                    return Err(
                        "The USB module draft did not match the requested configuration.".into(),
                    );
                }
                let verb = if save { "apply_save" } else { "apply" };
                self.guard(route)?;self.writer(route,client)?;
                match self.config_command(&format!("{verb} {owner}")) {
                    Ok(_) => self.reconcile(route, &config, save, true),
                    Err(_) if self.console.is_none() => self.reconcile(route, &config, save, true),
                    Err(error) => Err(error),
                }
            }
        }
    }
    fn capability_json(&mut self, command: &str) -> Result<Option<Value>, String> {
        let value = match self.exchange(command, ReplyKind::Json)? {
            Reply::Json(value) => value,
            Reply::Unsupported => return Ok(None),
            _ => unreachable!(),
        };
        if value["ok"] == false {
            let error = value["error"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 63
                        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                })
                .ok_or("USB module returned an invalid capability error.")?;
            return Err(format!("The USB module rejected the request: {error}"));
        }
        Ok(Some(value))
    }
    fn json(&mut self, command: &str) -> Result<Value, String> {
        self.capability_json(command)?
            .ok_or_else(|| "This module does not advertise the requested capability.".into())
    }
    fn unsupported(&mut self, route: &UsbRouteToken, actions: bool) -> Result<(), String> {
        self.status()?;
        if self.snapshot.route.as_ref() != Some(route) {
            return Err(STALE.into());
        }
        let marker = json!({"boot":route.boot,"route":route,"status":"unsupported"});
        if actions {
            self.snapshot.actions = Some(marker);
        } else {
            self.snapshot.events = Some(marker);
            self.baseline = None;
        }
        Ok(())
    }
    fn describe(&mut self, route: &UsbRouteToken) -> Result<(), String> {
        self.snapshot.actions = None;
        let mut offset = 0;
        let mut revision = None;
        let mut total = None;
        let mut ownership = Value::Null;
        let mut actions = vec![];
        let mut ids = HashSet::new();
        loop {
            let Some(reply) = self.capability_json(&format!("action describe {offset}"))? else {
                if offset == 0 {
                    return self.unsupported(route, true);
                }
                return Err("The USB action catalogue became unavailable during discovery.".into());
            };
            let (current_revision, current_total, next, page) =
                crate::actions::page(&reply, offset)?;
            let capability = reply
                .get("ownership")
                .map(crate::output_leases::capability)
                .transpose()?
                .unwrap_or(Value::Null);
            if revision.is_some_and(|v| v != current_revision)
                || total.is_some_and(|v| v != current_total)
                || revision.is_some() && ownership != capability
            {
                return Err("The USB action catalogue changed during discovery.".into());
            }
            revision = Some(current_revision);
            total = Some(current_total);
            ownership = capability;
            for action in page {
                if !ids.insert(action["id"].as_str().unwrap().to_owned()) {
                    return Err(crate::actions::INVALID.into());
                }
                actions.push(action);
            }
            if let Some(next) = next {
                offset = next;
            } else {
                break;
            }
        }
        self.status()?;
        if self.snapshot.route.as_ref() != Some(route) {
            return Err(STALE.into());
        }
        self.snapshot.actions = Some(
            json!({"boot":route.boot,"route":route,"status":"ready","catalogueRevision":revision,"actions":actions,"states":[],"ownership":ownership,"error":null}),
        );
        self.action(route, ActionRequest::State)
    }
    fn action(&mut self, route: &UsbRouteToken, action: ActionRequest) -> Result<(), String> {
        self.action_admitted(route, action, None)
    }
    fn action_admitted(&mut self, route: &UsbRouteToken, action: ActionRequest,
        admit: Option<&dyn Fn() -> Result<(), String>>) -> Result<(), String> {
        if matches!(action, ActionRequest::Describe) {
            return self.describe(route);
        }
        let mut cache = self
            .snapshot
            .actions
            .clone()
            .filter(|cache| cache["route"] == json!(route))
            .ok_or("Discover USB module actions first.")?;
        let revision = cache["catalogueRevision"]
            .as_u64()
            .ok_or(crate::actions::INVALID)?;
        let descriptors = cache["actions"]
            .as_array()
            .ok_or(crate::actions::INVALID)?
            .clone();
        let (command, request, invocation) = match action {
            ActionRequest::Describe => unreachable!(),
            ActionRequest::State => ("action_state", json!({}), false),
            ActionRequest::Invoke {
                catalogue_revision,
                action_id,
                values,
            } => (
                "action_invoke",
                json!({"catalogueRevision":catalogue_revision,"actionId":action_id,"values":values}),
                true,
            ),
            ActionRequest::Ownership { offset } => {
                ("action_ownership", json!({"offset":offset}), false)
            }
            ActionRequest::ClaimCurrent {catalogue_revision,action_id,token,ttl_ms} => (
                "action_claim_current",json!({"catalogueRevision":catalogue_revision,"actionId":action_id,"ownershipToken":token,"ttlMs":ttl_ms}),false),
            ActionRequest::Claim {
                catalogue_revision,
                action_id,
                values,
                token,
                ttl_ms,
            } => (
                "action_claim",
                json!({"catalogueRevision":catalogue_revision,"actionId":action_id,"values":values,"ownershipToken":token,"ttlMs":ttl_ms}),
                false,
            ),
            ActionRequest::Renew {
                token,
                lease_id,
                ttl_ms,
            } => (
                "action_renew",
                json!({"ownershipToken":token,"leaseId":lease_id,"ttlMs":ttl_ms}),
                false,
            ),
            ActionRequest::Release { token, lease_id } => (
                "action_release",
                json!({"ownershipToken":token,"leaseId":lease_id}),
                false,
            ),
            ActionRequest::InvokeOwned {
                catalogue_revision,
                action_id,
                values,
                token,
                lease_id,
            } => (
                "action_invoke_owned",
                json!({"catalogueRevision":catalogue_revision,"actionId":action_id,"values":values,"ownershipToken":token,"leaseId":lease_id}),
                true,
            ),
        };
        let mutating = !matches!(command, "action_state" | "action_ownership");
        if mutating && cache["status"] != "ready" {
            return Err("Refresh USB output state before another mutation.".into());
        }
        let lease_operation = matches!(
            command,
            "action_claim" | "action_claim_current"
                | "action_renew"
                | "action_release"
                | "action_ownership"
                | "action_invoke_owned"
        );
        if lease_operation && command != "action_ownership" && cache["ownership"].is_null() {
            return Err("The USB module does not advertise endpoint ownership.".into());
        }
        if command=="action_claim_current" && cache["ownership"]["fallbackPolicy"]!="capture-at-claim" {return Err("This USB module does not advertise atomic capture-at-claim.".into());}
        let child = if lease_operation {
            crate::output_leases::child(command, &request, revision, &descriptors)?
        } else if invocation {
            if request["catalogueRevision"].as_u64() != Some(revision) {
                return Err("The USB action catalogue changed; discover it again.".into());
            }
            let descriptor = descriptors
                .iter()
                .find(|a| a["id"] == request["actionId"])
                .ok_or("The USB module does not advertise that action.")?;
            let args = crate::actions::arguments(descriptor, &request["values"])?;
            format!(
                "invoke {revision} {}{}",
                descriptor["id"].as_str().unwrap(),
                if args.is_empty() {
                    String::new()
                } else {
                    format!(" {}", args.join(" "))
                }
            )
        } else {
            "state".into()
        };
        if let Some(admit) = admit {
            self.guard(route)?;
            admit()?;
            self.guard(route)?;
        }
        let result: Result<(), String> = (|| {
            let reply = self.json(&format!("action {child}"))?;
            self.status()?;
            if self.snapshot.route.as_ref() != Some(route) {
                return Err(STALE.into());
            }
            if let Some(capability) = reply.get("ownership") {
                if capability.is_object() {
                    cache["ownership"] = crate::output_leases::capability(capability)?;
                }
            }
            if command == "action_ownership" {
                cache["ownershipPage"] = crate::output_leases::ownership_page(
                    &reply,
                    revision,
                    request["offset"].as_u64().unwrap() as usize,
                )?;
            } else if matches!(command, "action_claim" | "action_claim_current" | "action_renew" | "action_release") {
                crate::output_leases::acknowledgement(&reply, revision, &request, command)?;
                if matches!(command,"action_claim"|"action_claim_current")
                    && descriptors
                        .iter()
                        .find(|a| a["id"] == request["actionId"])
                        .is_none_or(|a| a["endpoint"] != reply["endpoint"])
                {
                    return Err(crate::actions::INVALID.into());
                }
                cache["lastLease"] = crate::output_leases::lease_receipt(&reply);
            } else {
                if invocation && reply["id"] != request["actionId"] {
                    return Err(crate::actions::INVALID.into());
                }
                let states = crate::actions::states(&reply, revision, &descriptors, invocation)?;
                if invocation {
                    let existing = cache["states"]
                        .as_array_mut()
                        .ok_or(crate::actions::INVALID)?;
                    for state in states {
                        existing.retain(|prior| prior["id"] != state["id"]);
                        existing.push(state);
                    }
                } else {
                    cache["states"] = json!(states);
                }
                cache["status"] = json!("ready");
                cache["error"] = Value::Null;
            }
            Ok(())
        })();
        if let Err(error) = result {
            if admit.is_some() {
                let rejection = match error.as_str() {
                    "The USB module rejected the request: outputBusy" => Some(crate::actions::STANDALONE_OUTPUT_OWNED),
                    "The USB module rejected the request: staleCatalogue" => Some(crate::actions::STANDALONE_CATALOGUE_CHANGED),
                    _ => None,
                };
                if let Some(rejection) = rejection {
                    self.snapshot.actions = Some(cache);
                    return Err(rejection.into());
                }
            }
            cache["status"] = json!(if mutating { "uncertain" } else { "error" });
            cache["states"] = json!([]);
            cache["error"] = json!(if mutating {
                crate::actions::UNKNOWN
            } else {
                &error
            });
            self.snapshot.actions = Some(cache);
            return Err(if mutating {
                crate::actions::UNKNOWN.into()
            } else {
                error
            });
        }
        self.snapshot.actions = Some(cache);
        Ok(())
    }
    fn events(&mut self, route: &UsbRouteToken, cursor: Option<(u32, u32)>) -> Result<(), String> {
        if let Some((stream, after)) = cursor {
            if self
                .baseline
                .as_ref()
                .is_none_or(|(baseline, expected_stream, floor)| {
                    baseline != route || *expected_stream != stream || after < *floor
                })
            {
                return Err("Establish a fresh USB input baseline before reading events; earlier retained presses are not replayed.".into());
            }
        }
        let command = cursor.map_or_else(
            || "events state".into(),
            |(stream, after)| format!("events read {stream} {after}"),
        );
        let result: Result<(), String> = (|| {
            let Some(mut reply) = self.capability_json(&command)? else {
                if cursor.is_none() {
                    return self.unsupported(route, false);
                }
                return Err("The USB input event capability became unavailable.".into());
            };
            crate::panel_events::validate(&reply, cursor)?;
            let config = self
                .snapshot
                .config
                .as_ref()
                .ok_or("Read the USB module active configuration first.")?;
            if reply["buttonCount"] != config["layout"]["buttons"]
                || reply
                    .get("axisCount")
                    .is_some_and(|count| *count != config["layout"]["axes"])
            {
                return Err("USB event capabilities do not match the active module layout.".into());
            }
            self.status()?;
            if self.snapshot.route.as_ref() != Some(route) {
                return Err(STALE.into());
            }
            if cursor.is_none()
                && self.baseline.as_ref().is_none_or(|(prior, stream, _)| {
                    prior != route || Some(*stream as u64) != reply["stream"].as_u64()
                })
            {
                self.baseline = Some((
                    route.clone(),
                    reply["stream"].as_u64().unwrap() as u32,
                    reply["head"].as_u64().unwrap() as u32,
                ));
            }
            reply["boot"] = json!(route.boot);
            reply["route"] = json!(route);
            self.snapshot.events = Some(reply);
            Ok(())
        })();
        if result.is_err() {
            self.snapshot.events = None;
            self.baseline = None;
        }
        result
    }
    fn handle(&mut self, request: UsbRequest) -> Result<(), String> {
        match request {
            UsbRequest::Connect { port } => self.connect(&port, false),
            UsbRequest::ConnectExplicit { port } => self.connect(&port, true),
            UsbRequest::Disconnect => {
                self.close();
                Ok(())
            }
            UsbRequest::Refresh => self.refresh(),
            UsbRequest::ConfigRead { route } => self.guard(&route),
            UsbRequest::Claim { route, client_id } => self.claim(&route, &client_id),
            UsbRequest::Release { route, client_id } => {
                self.guard(&route)?;
                let owner = self.writer(&route, &client_id)?;
                self.config_command(&format!("release {owner}"))?;
                self.writer = None;
                self.snapshot.claimed_by = None;
                self.snapshot.draft = None;
                Ok(())
            }
            UsbRequest::ConfigChange {
                route,
                client_id,
                change,
            } => self.change(&route, &client_id, change),
            UsbRequest::Action { route, action } => {
                self.guard(&route)?;
                self.action(&route, action)
            }
            UsbRequest::EventsState { route } => {
                self.guard(&route)?;
                self.events(&route, None)
            }
            UsbRequest::EventsRead {
                route,
                stream,
                after,
            } => {
                self.guard(&route)?;
                self.events(&route, Some((stream, after)))
            }
        }
    }
}

enum Message {
    Request(UsbRequest, mpsc::Sender<Result<UsbSnapshot, String>>),
    StandaloneActionRead(String, Option<(String, u64)>, mpsc::Sender<Result<Value, String>>),
    StandaloneActionInvoke(String, crate::actions::StandaloneInvocation, crate::actions::StandaloneAdmission, mpsc::Sender<Result<Value, String>>),
    PrepareConfiguration(String, UsbRouteToken, String, bool, mpsc::Sender<Result<UsbConfigurationApproval, String>>),
    ApplyConfiguration(UsbConfigurationApproval, Arc<dyn Fn() -> Result<(), String> + Send + Sync>, mpsc::Sender<Result<UsbSnapshot, String>>),
    Shutdown,
}
pub(crate) struct ModuleUsbService {
    sender: mpsc::SyncSender<Message>,
    closed: Arc<AtomicBool>,
    latest: Arc<Mutex<UsbSnapshot>>,
    inputs:Arc<input_binding::Inputs>,
    io_cancel:Arc<Mutex<Option<Arc<dyn crate::transport::duplex::CancelIo>>>>,
    wake:Arc<osg_streams::NativeWake>,
    endpoint_activity: Arc<crate::output_leases::LeaseActivity>,
    worker: Mutex<Option<JoinHandle<()>>>,
}
impl ModuleUsbService {
    fn send_worker(&self, message: Message) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CLOSED.into());
        }
        self.sender.try_send(message).map_err(|error| match error {
            mpsc::TrySendError::Full(_) => "The USB module is busy; wait for the current request.".to_owned(),
            mpsc::TrySendError::Disconnected(_) => CLOSED.to_owned(),
        })?;
        self.wake.notify();
        Ok(())
    }

    pub fn new() -> Self {
        Self::with_factory(Box::new(NativeFactory), Timing::default())
    }
    pub(crate) fn with_activity(activity:Arc<crate::output_leases::LeaseActivity>, inventory:Arc<osg_streams::NativeWake>, recovery: Option<RecoverySource>)->Self{
        Self::with_factory_activity(Box::new(NativeFactory),Timing::default(),activity,Some(inventory),recovery)
    }
    fn with_factory(factory: Box<dyn Factory>, timing: Timing) -> Self {
        Self::with_factory_activity(factory,timing,Arc::default(),None,None)
    }
    fn with_factory_activity(factory:Box<dyn Factory>,timing:Timing,endpoint_activity:Arc<crate::output_leases::LeaseActivity>,inventory:Option<Arc<osg_streams::NativeWake>>,recovery:Option<RecoverySource>)->Self{
        let (sender, receiver) = mpsc::sync_channel(8);
        let closed = Arc::new(AtomicBool::new(false));
        let cancel = closed.clone();
        let latest = Arc::new(Mutex::new(UsbSnapshot::default()));
        let cache = latest.clone();
        let inputs=Arc::new(input_binding::Inputs::default());let worker_inputs=inputs.clone();
        let wake=Arc::new(osg_streams::NativeWake::default());let worker_wake=wake.clone();
        let io_cancel=Arc::new(Mutex::new(None));let worker_cancel=io_cancel.clone();
        let worker = thread::Builder::new()
            .name("osg-module-usb".into())
            .spawn(move || {
                let mut module = Worker::new(factory, timing, cancel.clone());
                let _=worker_wake.bind_thread(thread::current());module.wake=worker_wake.clone();
                module.inputs=worker_inputs;module.io_cancel=worker_cancel;module.recovery=recovery;
                let publish=|module:&Worker|{
                    *cache.lock().unwrap_or_else(|p|p.into_inner())=module.snapshot.clone();
                    module.inputs.changed();
                    if let Some(inventory) = &inventory { inventory.notify(); }
                };
                while !cancel.load(Ordering::Acquire) {
                    let observed=worker_wake.observed();
                    match module.metadata_updates(){
                        Ok(true)=>publish(&module),
                        Err(error)=>{module.snapshot.error=Some(error);publish(&module);},
                        Ok(false)=>{},
                    }
                    match receiver.try_recv() {
                        Ok(Message::StandaloneActionInvoke(key, invocation, admit, reply)) => {
                            let result = module.standalone_action_invoke(&key, &invocation, admit);
                            module.snapshot.error = result.as_ref().err().cloned();
                            publish(&module);
                            let _ = reply.send(result);
                        }
                        Ok(Message::StandaloneActionRead(key, expected, reply)) => {
                            let result = module.standalone_action_read(&key, expected.as_ref().map(|(hash, revision)| (hash.as_str(), *revision)));
                            module.snapshot.error = result.as_ref().err().cloned();
                            publish(&module);
                            let _ = reply.send(result);
                        }
                        Ok(Message::PrepareConfiguration(key, route, requester, reset, reply)) => {
                            let result = module.prepare_configuration(key, route, requester, reset);
                            module.snapshot.error = result.as_ref().err().cloned();
                            publish(&module);
                            let _ = reply.send(result);
                        }
                        Ok(Message::ApplyConfiguration(plan, admit, reply)) => {
                            let result = module.apply_configuration(&plan, admit);
                            module.snapshot.error = result.as_ref().err().cloned();
                            publish(&module);
                            let _ = reply.send(result.map(|_| module.snapshot.clone()));
                        }
                        Ok(Message::Request(request, reply)) => {
                            let mut result = module.handle(request);
                            module.snapshot.error = result.as_ref().err().cloned();
                            if let Err(error)=module.metadata_updates(){module.snapshot.error=Some(error.clone());result=Err(error);}
                            publish(&module);
                            let _ = reply.send(result.map(|_| module.snapshot.clone()));
                        }
                        Ok(Message::Shutdown) | Err(mpsc::TryRecvError::Disconnected) => break,
                        Err(mpsc::TryRecvError::Empty) => {worker_wake.wait_scheduled(observed,None);}
                    }
                }
                module.close();
                publish(&module);
                while let Ok(message) = receiver.try_recv() {
                    match message {
                        Message::Request(_, reply) | Message::ApplyConfiguration(_, _, reply) => { let _ = reply.send(Err(CLOSED.into())); }
                        Message::PrepareConfiguration(_, _, _, _, reply) => { let _ = reply.send(Err(CLOSED.into())); }
                        Message::StandaloneActionRead(_, _, reply) | Message::StandaloneActionInvoke(_, _, _, reply) => { let _ = reply.send(Err(CLOSED.into())); }
                        Message::Shutdown => {}
                    }
                }
            });
        let worker = match worker {
            Ok(worker) => Some(worker),
            Err(error) => {
                closed.store(true, Ordering::Release);
                latest.lock().unwrap_or_else(|p| p.into_inner()).error =
                    Some(format!("USB module worker could not start: {error}"));
                None
            }
        };
        Self {
            sender,
            closed,
            latest,
            inputs,io_cancel,wake,
            endpoint_activity,
            worker: Mutex::new(worker),
        }
    }
    /// Cached observations only: this never opens a port or claims anything.
    pub(crate) fn metadata_snapshot(&self)->UsbSnapshot{
        let cached=self.latest.lock().unwrap_or_else(|p|p.into_inner());
        UsbSnapshot {connected:cached.connected,port:cached.port.clone(),identity:cached.identity.clone(),
            route:cached.route.clone(),config:cached.config.clone(),observed_at_ms:cached.observed_at_ms,
            error:cached.error.clone(),..Default::default()}
    }
    pub(crate) fn try_metadata_snapshot(&self) -> Option<UsbSnapshot> {
        let cached = match self.latest.try_lock() {
            Ok(cached) => cached,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        Some(UsbSnapshot {connected:cached.connected,port:cached.port.clone(),identity:cached.identity.clone(),
            route:cached.route.clone(),config:cached.config.clone(),observed_at_ms:cached.observed_at_ms,
            error:cached.error.clone(),..Default::default()})
    }
    pub fn snapshot(&self) -> UsbSnapshot {
        let mut snapshot=self.latest
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(capture)=self.inputs.current(){
            let input=capture.snapshot();
            if snapshot.route.as_ref()==Some(&input.route){
                snapshot.events=Some(if input.ready {
                    let mut state=input.state.as_ref().map(|state|state.as_ref().clone()).unwrap_or(Value::Null);
                    state["route"]=json!(input.route);state["boot"]=json!(input.route.boot);state
                }else{json!({"status":"unavailable","route":input.route,"error":input.error})});
            }
        }
        snapshot
    }
    pub(crate) fn input_capture(&self)->Option<Arc<stream::Capture>>{self.inputs.current()}
    pub(crate) fn watch_inputs(&self,wake:Arc<osg_streams::NativeWake>){self.inputs.watch(wake)}
    pub(crate) fn output_activity(&self)->bool{self.endpoint_activity.active()}
    pub fn request(&self, request: UsbRequest) -> Result<UsbSnapshot, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err(CLOSED.into());
        }
        let lease=match &request{
            UsbRequest::Action{route,action:ActionRequest::ClaimCurrent{..}}=>Some((format!("{}:{}:{}",route.module_id,route.connection_generation,route.boot),"action_claim_current",None)),
            UsbRequest::Action{route,action:ActionRequest::Claim{..}}=>Some((format!("{}:{}:{}",route.module_id,route.connection_generation,route.boot),"action_claim",None)),
            UsbRequest::Action{route,action:ActionRequest::Renew{lease_id,..}}=>Some((format!("{}:{}:{}",route.module_id,route.connection_generation,route.boot),"action_renew",Some(u64::from(*lease_id)))),
            UsbRequest::Action{route,action:ActionRequest::Release{lease_id,..}}=>Some((format!("{}:{}:{}",route.module_id,route.connection_generation,route.boot),"action_release",Some(u64::from(*lease_id)))),
            UsbRequest::Action{route,action:ActionRequest::InvokeOwned{lease_id,..}}=>Some((format!("{}:{}:{}",route.module_id,route.connection_generation,route.boot),"action_invoke_owned",Some(u64::from(*lease_id)))),
            _=>None,
        };
        let attempt=lease.as_ref().map(|_|self.endpoint_activity.begin());
        let (sender, receiver) = mpsc::channel();
        if let Err(error)=self.sender.try_send(Message::Request(request,sender)){
            if let Some(attempt)=attempt{attempt.unsent();}
            return Err(match error {
                    mpsc::TrySendError::Full(_) => {
                        "The USB module is busy; wait for the current request."
                    }
                    mpsc::TrySendError::Disconnected(_) => CLOSED,
                }.to_owned());
        }
        self.wake.notify();
        let result=receiver.recv().map_err(|_|CLOSED.to_owned()).and_then(|result|result);
        if let (Some(attempt),Some((scope,command,id)))=(attempt,lease){let receipt=result.as_ref().ok().and_then(|snapshot|snapshot.actions.as_ref()).map(|actions|&actions["lastLease"]);attempt.finish(&scope,command,id,receipt);}
        result
    }
    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::Release);
        let cancel=self.io_cancel.lock().unwrap_or_else(|p|p.into_inner()).clone();
        if let Some(cancel)=cancel{cancel.cancel();}
        let _ = self.sender.try_send(Message::Shutdown);
        self.wake.notify();
        if let Some(worker) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = worker.join();
        }
    }
}
impl Drop for ModuleUsbService {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
#[path = "module_usb_tests.rs"]
pub(crate) mod tests;
