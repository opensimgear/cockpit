//! USB companion transport. Operator messages stay on the local side of Hub.
mod boot_wait;
mod flash_approval;
mod forget_approval;
pub use forget_approval::{UsbForgetApproval, USB_FORGET_OUTCOME_UNCERTAIN};
mod provision_approval;
pub use provision_approval::{UsbProvisionApproval, USB_PROVISION_OUTCOME_UNCERTAIN};
mod manager_flash;
pub use flash_approval::{FlashApprovalEvidence, FlashAuthorization};
pub mod native_duplex;
mod flash;
mod reconnect;
mod recovery;
mod read_pump;
mod serial_write;
mod status_observation;
mod pairing;
mod wire;
use wire::Wire;
use status_observation::StatusObserver;
use base64::{engine::general_purpose::STANDARD, Engine};
pub use flash::*;
use osg_companion_service::Hub;
use serde_json::{json, Value};
use serialport::SerialPortType;
use osg_streams::NativeWake;
use read_pump::ReadPump;
use sha2::{Digest, Sha256};
use std::{
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    sync::{
        mpsc::{self, Receiver, SyncSender},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::{Duration, Instant},
};
use zeroize::Zeroize;
const USB_STATUS_WATCH_REQUIRED: &str =
    "Update this ESP32 companion's firmware for direct USB. Cockpit requires USB status notifications.";

pub fn ports() -> Result<Value, String> {
    let rows = serialport::available_ports().map_err(|_| "Cannot enumerate USB serial devices.")?;
    Ok(json!(rows.into_iter().filter_map(|p|match p.port_type{
        SerialPortType::UsbPort(info)=>Some(json!({"port":p.port_name,"name":info.product.unwrap_or_else(||"USB serial device".into()),"vid":info.vid,"pid":info.pid,"serial":info.serial_number})),
        _=>None
    }).collect::<Vec<_>>()))
}
fn assignment_hash(host:&Value,companion:&str)->Option<String>{
    host["instances"].as_array()?.iter().find(|a|a["companionId"]==companion)?
        ["publicationHash"].as_str().map(str::to_owned)
}
fn panel_retry_allowed(blocked:Option<&str>,current:Option<&str>)->bool{
    blocked.is_none() || blocked!=current
}
fn clear_recovered_error(state:&mut Value,status:Option<&str>){
    if matches!(status,Some("live-armed"|"live-disarmed"|"awaiting-assignment")){
        if let Some(state)=state.as_object_mut(){state.remove("lastHostError");state.remove("deviceStatus");}
    }
}
fn refresh_panel_recovery(state:&mut Value,device:&Value,blocked:&mut Option<String>){
    // A rejection applies only until this panel succeeds or its decoder changes.
    // Keeping it after recovery would suppress reconnects on a later USB fault.
    let recovered=matches!(device["status"].as_str(),Some("live-armed"|"live-disarmed"|"awaiting-assignment"));
    let updated=state["device"]["firmwareVersion"].as_str().zip(device["firmwareVersion"].as_str()).is_some_and(|(previous,current)|previous!=current);
    if recovered||updated{
        *blocked=None;
        if let Some(state)=state.as_object_mut(){state.remove("deviceStatus");}
    }
    clear_recovered_error(state,device["status"].as_str());
}
fn same_usb_candidate(candidate: &Value, current: &Value) -> bool {
    ["port", "vid", "pid", "serial"].iter().all(|key| candidate[key] == current[key])
}
fn accepts_status(frame: &Value, nonce: &str, watch: Option<&str>, companion: Option<&str>) -> bool {
    if frame["protocolVersion"] != 2 || frame["deviceType"] != "esp32" {
        return false;
    }
    match frame.get("type") {
        Some(kind) if kind == "status-event" => watch.is_some()
            && companion.is_some()
            && frame["requestId"].as_str() == watch
            && frame["companionId"].as_str() == companion,
        None => !nonce.is_empty() && frame["requestId"].as_str() == Some(nonce),
        _ => false,
    }
}
fn status_probe(nonce: &str, watch: Option<&str>, revalidate: bool) -> Value {
    match watch.filter(|_| !revalidate) {
        Some(watch) => json!({"command":"status-ping","requestId":nonce,"watchId":watch}),
        None => json!({"command":"status","requestId":nonce}),
    }
}

fn accepts_status_pong(frame: &Value, nonce: &str, watch: Option<&str>) -> bool {
    frame["type"] == "status-alive" && !nonce.is_empty()
        && watch.is_some() && frame["watchId"].as_str() == watch
        && frame["requestId"].as_str() == Some(nonce)
}
fn safe_panel_operation(device: &Value) -> Option<Value> {
    let operation = device.get("operation")?;
    let safe = osg_companion_service::operation::validate_panel_operation(operation,
        operation["instanceId"].as_str()?, operation["publicationHash"].as_str()?).ok()?;
    if safe.get("sessionId").is_some_and(|session| session != &device["sessionId"])
        || safe.get("generation").is_some_and(|generation| generation != &device["generation"]) { return None; }
    Some(safe)
}
fn safe_render_profile(device:&Value)->Option<Value>{
    let profile=osg_companion_service::render_profile::validate(device.get("renderProfile")?).ok()?;
    (profile["firmwareVersion"]==device["firmwareVersion"]&&profile["boardProfile"]==device["boardProfile"]).then_some(profile)
}
fn block_failed_panel(host: &Value, device: &Value, blocked: &mut Option<String>) {
    let Some(operation) = safe_panel_operation(device).filter(|operation| operation["phase"] == "failed") else { return; };
    if host["instances"].as_array().is_some_and(|rows| rows.iter().any(|row|
        row["companionId"] == device["companionId"] && row["instanceId"] == operation["instanceId"]
            && row["publicationHash"] == operation["publicationHash"])) {
        if recovery::transport_failure(device) {
            // A generic panel-load event can precede the full verified status
            // for an interrupted image download. Only that exact transport
            // failure may release its assignment's earlier generic rejection.
            if blocked.as_deref()==operation["publicationHash"].as_str() { *blocked=None; }
        } else {
            *blocked = operation["publicationHash"].as_str().map(str::to_owned);
        }
    }
}
fn status_clock_ms() -> u64 {
    static STARTED: OnceLock<Instant> = OnceLock::new();
    STARTED.get_or_init(Instant::now).elapsed().as_millis().min(u64::MAX as u128) as u64
}
enum Action {
    Record(Value),
    ForgetApproved(UsbForgetApproval, FlashAuthorization, SyncSender<Result<Value, String>>),
    ProvisionApproved(
        UsbProvisionApproval,
        FlashAuthorization,
        Box<dyn FnOnce() -> Result<Value, String> + Send>,
        SyncSender<Result<Value, String>>,
    ),
    Provision(Value, String),
    Arm,
    Stop,
}
struct Link {
    forget_fence: Arc<Mutex<bool>>,
    port: String,
    tx: SyncSender<Action>,
    wake: Arc<NativeWake>,
    state: Arc<Mutex<Value>>,
    join: Option<thread::JoinHandle<()>>,
}
impl Link {
    fn send(&self, action: Action) -> Result<(), String> {
        self.tx.try_send(action).map_err(|_| "USB device is busy or disconnected.".to_owned())?;
        self.wake.notify();
        Ok(())
    }
}
pub type FlashObserver = Arc<dyn Fn(&Value) + Send + Sync>;

#[derive(Default)]
pub struct Manager {
    flash_observer: Option<FlashObserver>,
    status_observer: StatusObserver,
    discovery_observer: StatusObserver,
    flash_state: Arc<Mutex<Value>>,
    flash_candidates: Arc<Mutex<Vec<Value>>>,
    flash_owner: Arc<Mutex<Option<String>>>,
    flash_incarnation: Arc<AtomicU64>,
    operation: Arc<Mutex<()>>,
    auto_released: AtomicBool,
    detection: Mutex<reconnect::Detection>,
    links: Mutex<std::collections::BTreeMap<String,Link>>,
    selected: Mutex<Option<String>>,
}
impl Manager {
    /// Cached public USB state only. Hold source ownership through publication;
    /// callers must acquire Hub ownership inside this callback, never outside it.
    pub fn with_committed_status<R>(&self, publish: impl FnOnce(Vec<Value>) -> R) -> R {
        let links = self.links.lock().unwrap_or_else(|p| p.into_inner());
        let states = links.values().map(|link| link.state.lock().unwrap_or_else(|p|p.into_inner())).collect::<Vec<_>>();
        publish(states.iter().map(|state| (**state).clone()).collect())
    }

    pub fn with_observers(
        observer: FlashObserver,
        status_changed: impl Fn() + Send + Sync + 'static,
        discovery_changed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let mut manager = Self::default();
        manager.flash_observer = Some(observer);
        manager.status_observer = StatusObserver::new(status_changed);
        manager.discovery_observer = StatusObserver::new(discovery_changed);
        manager
    }

    pub fn status(&self) -> Value {
        let flashing = self
            .flash_state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if flashing["flashing"] == true
            || flashing["flashFinished"] == true
            || flashing["flashError"].is_string() || flashing["flashCancelled"]==true
        {
            return flashing;
        }
        let selected=self.selected.lock().unwrap_or_else(|p|p.into_inner()).clone();
        let devices=self.statuses();
        let mut status=devices.iter().find(|v|v["port"].as_str()==selected.as_deref()).or_else(||devices.first()).cloned()
            .unwrap_or(json!({"connected":false,"stage":"Choose a USB device"}));
        status["devices"]=json!(devices);status
    }
    pub fn statuses(&self)->Vec<Value>{
        self.links.lock().unwrap_or_else(|p|p.into_inner()).values().map(|link| {
            let mut status = link.state.lock().unwrap_or_else(|p|p.into_inner()).clone();
            let observed = status.as_object_mut().and_then(|state|state.remove("_statusObservedMs")).and_then(|value|value.as_u64());
            if let Some(state) = status.as_object_mut() { state.remove("_usbForgetEpoch"); }
            status["statusAgeMs"] = observed.map(|at|json!(status_clock_ms().saturating_sub(at))).unwrap_or(Value::Null);
            status
        }).collect()
    }
    fn selected_link(&self)->Option<(String,Arc<Mutex<Value>>)>{
        let selected=self.selected.lock().unwrap_or_else(|p|p.into_inner()).clone()?;
        self.links.lock().unwrap_or_else(|p|p.into_inner()).get(&selected).map(|l|(l.port.clone(),l.state.clone()))
    }
    pub fn attach(&self, port: &str, hub: Hub) -> Result<(), String> {
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        if self.auto_released.swap(false, Ordering::SeqCst) {
            self.discovery_observer.notify();
        }
        self.attach_inner(port, hub, None)?;
        let mut selected = self.selected.lock().unwrap_or_else(|p|p.into_inner());
        if selected.as_deref() != Some(port) {
            *selected = Some(port.into());
            drop(selected);
            self.status_observer.notify();
        }
        Ok(())
    }
    fn attach_inner(&self, port: &str, hub: Hub, expected: Option<String>) -> Result<(), String> {
        {
            let mut flash = self.flash_state.lock().unwrap_or_else(|p| p.into_inner());
            if flash["flashing"] == true {
                return Err("Wait for firmware installation to finish.".into());
            }
            if !flash.is_null() {
                *flash = Value::Null;
                if let Some(observe) = &self.flash_observer { observe(&flash); }
            }
        }
        if self.links.lock().unwrap_or_else(|p|p.into_inner()).get(port)
            .is_some_and(|link| link.join.as_ref().is_some_and(|worker| !worker.is_finished())
                && link.state.lock().unwrap_or_else(|p| p.into_inner())["connected"] == true) {
            return Ok(());
        }
        let valid = ports()?
            .as_array()
            .is_some_and(|rows| rows.iter().any(|p| p["port"].as_str() == Some(port)));
        if !valid {
            return Err("Choose a connected USB serial device.".into());
        }
        self.shutdown_port(port);
        // Once setup owns this port, normal unplug/replug discovery may use it.
        if expected.is_some(){
            self.flash_incarnation.fetch_add(1, Ordering::SeqCst);
            self.flash_candidates.lock().unwrap_or_else(|p|p.into_inner()).retain(|candidate|candidate["port"]!=port);
        }
        let port_name = port.to_owned();
        let state = Arc::new(Mutex::new(
            json!({"connected":true,"ready":false,"stage":"Connecting to device","port":port}),
        ));
        // The detector already verified this paired identity. Retain it only
        // for diagnostics if opening fails before a fresh status arrives; no
        // session, readiness or input authority is inferred from this hint.
        if let Some(companion)=expected.as_deref() {
            state.lock().unwrap_or_else(|p|p.into_inner())["device"]=json!({"companionId":companion});
        }
        let (tx, rx) = mpsc::sync_channel(8);
        let public = state.clone();
        let path = port.to_owned();
        let observer = self.status_observer.clone();
        let discovery = self.discovery_observer.clone();
        let wake = Arc::new(NativeWake::default());
        let worker_wake = wake.clone();
        let join = thread::spawn(move || {
            let result = worker(&hub, &rx, &public, expected.as_deref(), &observer, worker_wake,
                |baud, wake| ReadPump::open(&path, baud, wake));
            if let Err(error) = result {
                let paired=hub.command(&json!({"command":"companion_status"})).ok();
                let mut state=public.lock().unwrap_or_else(|p|p.into_inner());
                state["lastHostError"]=json!(error);
                let can_reconnect=expected.is_some() || paired.as_ref().is_some_and(|host|
                    host["clients"].as_array().is_some_and(|clients|clients.iter().any(|client|
                        client["companionId"].is_string() && client["companionId"]==state["device"]["companionId"])));
                if error == USB_STATUS_WATCH_REQUIRED {
                    state["stage"] = json!(USB_STATUS_WATCH_REQUIRED);
                    state["ready"] = json!(false);
                    if let Some(fields) = state.as_object_mut() { fields.remove("recovery"); }
                } else if can_reconnect {
                    state["stage"]=json!("USB connection interrupted; reconnecting automatically");
                    state["recovery"]=json!({"phase":"waiting-for-device","attempt":0,"nextRetryMs":0,"message":"USB connection interrupted; reconnecting automatically"});
                } else {
                    state["stage"]=json!("USB connection failed. Reconnect the device and try again.");
                }
            }
            {
                let mut state = public.lock().unwrap_or_else(|p| p.into_inner());
                state["connected"] = json!(false);
                state["provisioning"] = json!(false);
            }
            observer.notify();
            discovery.notify();
        });
        self.links.lock().unwrap_or_else(|p|p.into_inner()).insert(port.into(),Link {
            forget_fence: Arc::new(Mutex::new(true)),
            port: port_name,
            tx,
            wake,
            state,
            join: Some(join),
        });
        let mut selected=self.selected.lock().unwrap_or_else(|p|p.into_inner());
        if selected.is_none(){*selected=Some(port.into());}
        drop(selected);
        self.status_observer.notify();
        Ok(())
    }
    pub fn pairing_ports(&self, hub: &Hub, selected: Option<&str>) -> Result<Value, String> {
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        if self.flash_state.lock().unwrap_or_else(|p|p.into_inner())["flashing"] == true {
            return Ok(json!(self.refresh_install_candidates(&ports()?, selected)));
        }
        let paired = hub.command(&json!({"command":"companion_status"}))?["clients"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let statuses=self.statuses();
        let rows = ports()?.as_array().cloned().unwrap_or_default();
        let mut candidates = Vec::new();
        for row in rows {
            let port = row["port"].as_str().unwrap_or("");
            let status=statuses.iter().find(|v|v["port"]==port).cloned().unwrap_or(Value::Null);
            if status["connected"] == true
                && status["port"] == port
                && !status["device"]["companionId"].is_string()
            {
                // A read-only firmware check is not evidence of a paired device.
                // Retain only the exact previously enumerated unpaired candidate.
                if selected.is_none() && self.flash_owner.lock().unwrap_or_else(|p|p.into_inner()).is_none()
                    && self.flash_candidates.lock().unwrap_or_else(|p|p.into_inner()).iter().any(|candidate|same_usb_candidate(candidate,&row)){
                    candidates.push(row);
                }
                continue;
            }
            let identity = if status["connected"] == true && status["port"] == port {
                status["device"]["companionId"]
                    .as_str()
                    .filter(|id| paired.iter().any(|c| c["companionId"] == *id))
                    .map(str::to_owned)
            } else if !paired.is_empty()
                && [0x303a, 0x1a86, 0x10c4, 0x0403].contains(&row["vid"].as_u64().unwrap_or(0))
            {
                reconnect::inspect(port, &paired).ok().flatten()
            } else {
                None
            };
            if candidate_visible(identity.as_deref(), selected) {
                candidates.push(row);
            }
        }
        self.cache_flash_candidates(&candidates, selected);
        Ok(json!(candidates))
    }
    /// Validate the previously inspected selection without opening its UART.
    /// Opening it again can disturb a manually entered ROM download session.
    pub fn flash_candidate_available(&self, port: &str) -> Result<bool, String> {
        let current = ports()?;
        let cached = self.flash_candidates.lock().unwrap_or_else(|p| p.into_inner());
        let status = self.status();
        if status["connected"] == true && status["port"] == port {
            return Ok(false);
        }
        Ok(current.as_array().is_some_and(|rows| rows.iter().any(|row|
            row["port"] == port && cached.iter().any(|candidate| same_usb_candidate(candidate, row)))))
    }
    pub fn update_candidate_available(&self, port:&str, companion:&str)->Result<bool,String>{
        if self.flash_owner.lock().unwrap_or_else(|p|p.into_inner()).as_deref()!=Some(companion){return Ok(false);}
        let current=ports()?;
        let cached=self.flash_candidates.lock().unwrap_or_else(|p|p.into_inner());
        Ok(current.as_array().is_some_and(|rows|rows.iter().any(|row|row["port"]==port && cached.iter().any(|candidate|same_usb_candidate(candidate,row)))))
    }
    /// Explicit release lasts until a manual connection or application restart.
    pub fn release(&self) {
        let _operation = self.operation.lock().unwrap_or_else(|p| p.into_inner());
        self.flash_incarnation.fetch_add(1, Ordering::SeqCst);
        self.auto_released.store(true, Ordering::SeqCst);
        let selected=self.selected.lock().unwrap_or_else(|p|p.into_inner()).clone();
        if let Some(port)=selected{self.shutdown_port(&port);}
    }
    pub fn release_port(&self,port:&str){
        let _operation=self.operation.lock().unwrap_or_else(|p|p.into_inner());
        self.flash_incarnation.fetch_add(1, Ordering::SeqCst);
        self.auto_released.store(true,Ordering::SeqCst);self.shutdown_port(port);
    }
    /// Only a nonce-matched saved identity already paired with this Hub can reconnect.
    /// Detection never flashes, provisions, resets credentials, or assigns a panel.
    pub fn reconnect_detected(&self, hub: &Hub) -> Result<Option<Duration>, String> {
        let Ok(_operation) = self.operation.try_lock() else {
            return Ok(Some(Duration::from_secs(2)));
        };
        if self.auto_released.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let status = self.status();
        if status["flashing"] == true
            || status["flashFinished"] == true
            || status["flashError"].is_string()
        {
            return Ok(None);
        }
        let paired = hub.command(&json!({"command":"companion_status"}))?["clients"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if paired.is_empty() {
            return Ok(None);
        }
        let rows = ports()?.as_array().cloned().unwrap_or_default();
        let mut detection = self.detection.lock().unwrap_or_else(|p| p.into_inner());
        let candidates = self.flash_candidates.lock().unwrap_or_else(|p| p.into_inner());
        let active=self.statuses();
        let mut rows: Vec<_> = rows.into_iter().filter(|row|
            !active.iter().any(|link|link["connected"]==true && link["port"]==row["port"]) &&
            !candidates.iter().any(|candidate| same_usb_candidate(candidate, row))).collect();
        drop(candidates);
        for port in detection.candidates(&rows) {
            if let Ok(Some(id)) = reconnect::probe(&port, &paired) {
                if self.attach_inner(&port, hub.clone(), Some(id)).is_ok() {
                    rows.retain(|row| row["port"] != port);
                }
            }
        }
        Ok(detection.next_retry(&rows))
    }
    fn enqueue(&self, action: Action) -> Result<(), String> {
        let selected=self.selected.lock().unwrap_or_else(|p|p.into_inner()).clone().ok_or("Connect a USB device first.")?;
        let links=self.links.lock().unwrap_or_else(|p|p.into_inner());
        links.get(&selected).ok_or("Connect a USB device first.")?.send(action)
    }
    pub fn scan(&self)->Result<(),String>{
        if self.status()["scanning"]==true{return Err("A Wi-Fi scan is already running.".into());}
        self.record(json!({"command":"scan-wifi"}))?;
        if let Some((_,public))=self.selected_link(){
            self.status_observer.set_fields(&public, [("scanning", json!(true)), ("scanError", Value::Null)]);
        }
        Ok(())
    }
    pub fn record(&self, v: Value) -> Result<(), String> {
        self.enqueue(Action::Record(v))
    }
    pub fn record_for(&self, companion: Option<&str>, v: Value) -> Result<(), String> {
        let Some(companion) = companion else { return self.record(v); };
        let links = self.links.lock().unwrap_or_else(|p|p.into_inner());
        let mut matching = links.values().filter(|link| {
            let state = link.state.lock().unwrap_or_else(|p|p.into_inner());
            state["connected"] == true && state["ready"] == true && state["device"]["companionId"] == companion
        });
        let link = matching.next().ok_or("The selected companion is not connected by USB.")?;
        if matching.next().is_some() { return Err("The companion appears on multiple USB ports. Reconnect the exact device.".into()); }
        link.send(Action::Record(v))
    }
    pub fn provision(&self, v: Value, companion: String) -> Result<(), String> {
        let _operation = self.operation.lock().unwrap_or_else(|p|p.into_inner());
        let result = self.enqueue(Action::Provision(v, companion));
        if result.is_ok() {
            let link=self.selected_link();
            if let Some((port,state))=link{
                self.flash_incarnation.fetch_add(1, Ordering::SeqCst);
                self.flash_candidates.lock().unwrap_or_else(|p|p.into_inner()).retain(|candidate|candidate["port"]!=port);
                self.status_observer.set(&state,"provisioning",json!(true));
            }
        }
        result
    }
    pub fn arm(&self) -> Result<(), String> {
        self.enqueue(Action::Arm)
    }
    fn shutdown_port(&self,port:&str){
        let link=self.links.lock().unwrap_or_else(|p|p.into_inner()).remove(port);
        if let Some(mut link)=link{
            // Lifecycle revocation and an approved native write share this short fence.
            *link.forget_fence.lock().unwrap_or_else(|p|p.into_inner()) = false;
            self.status_observer.notify();
            let _=link.send(Action::Stop);drop(link.tx);link.wake.notify();
            if let Some(join)=link.join.take(){let _=join.join();}
        }
    }
    pub fn shutdown(&self){
        let _operation = self.operation.lock().unwrap_or_else(|p|p.into_inner());
        self.flash_incarnation.fetch_add(1, Ordering::SeqCst);
        let ports:Vec<_>=self.links.lock().unwrap_or_else(|p|p.into_inner()).keys().cloned().collect();
        for port in ports{self.shutdown_port(&port);}
    }
}
impl Drop for Manager {
    fn drop(&mut self) {
        self.shutdown();
    }
}
fn candidate_visible(paired: Option<&str>, selected: Option<&str>) -> bool {
    match selected {
        Some(selected) => paired == Some(selected),
        None => paired.is_none(),
    }
}
#[cfg(test)]
mod candidate_tests {
    use super::*;
    #[test]
    fn pairing_excludes_known_devices_but_settings_only_lists_the_selected_device() {
        assert!(candidate_visible(None, None));
        assert!(!candidate_visible(Some("paired"), None));
        assert!(candidate_visible(Some("paired"), Some("paired")));
        assert!(!candidate_visible(Some("other"), Some("paired")));
        assert!(!candidate_visible(None, Some("paired")));
        // A removed identity is no longer classified as paired, so it is eligible again.
        assert!(candidate_visible(None, None));
    }
}
fn send(port: &mut ReadPump, v: &Value, public:&Arc<Mutex<Value>>) -> Result<(), String> {
    serial_write::send_native(&mut *port.writer,port.baud,v,public,false)
}
fn reply_frames(value: &Value) -> Result<Vec<Value>, String> {
    let bytes = serde_json::to_vec(value).map_err(|_| "Invalid reply.")?;
    if bytes.len() > 32768 {
        return Ok(vec![
            json!({"ok":false,"type":"error","error":"Panel exceeds ESP32 memory budget."}),
        ]);
    }
    if bytes.len() <= 4096 {
        return Ok(vec![value.clone()]);
    }
    let id = uuid::Uuid::new_v4().to_string();
    let hash = format!("sha256:{:x}", Sha256::digest(&bytes));
    let mut frames =
        vec![json!({"type":"transfer-start","id":id,"bytes":bytes.len(),"sha256":hash})];
    for (index, chunk) in bytes.chunks(2048).enumerate() {
        frames.push(
            json!({"type":"transfer-chunk","id":id,"index":index,"base64":STANDARD.encode(chunk)}),
        );
    }
    frames.push(json!({"type":"transfer-end","id":id}));
    Ok(frames)
}
fn approve(hub: &Hub, id: &str) -> Result<bool, String> {
    let state = hub.command(&json!({"command":"companion_status"}))?;
    if let Some(p) = state["pending"].as_array().and_then(|a| {
        a.iter()
            .find(|p| p["companionId"].as_str() == Some(id) && p["approved"] != true)
    }) {
        hub.command(
            &json!({"command":"companion_approve","requestId":p["requestId"],"companionId":id}),
        )?;
        return Ok(true);
    }
    Ok(false)
}
struct Provisioning {
    companion: String,
    at: Instant,
    assignment: Option<Value>,
    offer_request: Option<String>,
    authorize: Option<FlashAuthorization>,
}
fn worker(
    hub: &Hub,
    rx: &Receiver<Action>,
    public: &Arc<Mutex<Value>>,
    expected: Option<&str>,
    observer: &StatusObserver,
    wake: Arc<NativeWake>,
    mut open: impl FnMut(u32, Arc<NativeWake>) -> Result<ReadPump, String>,
) -> Result<(), String> {
    const DISCOVERY_RETRY: Duration = Duration::from_millis(500);
    const LIVENESS_INTERVAL: Duration = Duration::from_secs(1);
    let _ = wake.bind_thread(thread::current());
    let mut port = open(115200, wake.clone())?;
    let mut wire = Wire::new(wake.clone());
    public.lock().unwrap_or_else(|p|p.into_inner())["_usbForgetEpoch"] = json!(wire.connection);
    let mut pending_forget: Option<forget_approval::PendingForget> = None;
    let result = (|| {
        let started = Instant::now();
        let mut baud_switched = Instant::now();
        let mut probe_framing_error = false;
        let mut startup_hint_seen = false;
        let mut last_probe = Instant::now() - DISCOVERY_RETRY;
        let mut last_status = None;
        let mut scan_started:Option<Instant>=None;
        let mut recovery = recovery::Retry::default();
        let mut blocked_panel:Option<String>=None;
        let mut stopped_panel:Option<String>=None;
        let mut ready = false;
        let mut nonce = String::new();
        let mut snapshot_requested = false;
        let mut status_watch: Option<String> = None;
        let mut status_watch_ready = false;
        let mut recoverable = false;
        let mut provision: Option<Provisioning> = None;
        let mut pending_provision: Option<provision_approval::PendingProvision> = None;
        let mut line = Vec::new();
        let mut overflow = false;
        loop {
            let observed = wake.observed();
            hub.tick(hub.now_ms());
            if let Some(pending) = pending_forget.as_mut() { pending.expire(); }
            if pending_forget.as_ref().is_some_and(|pending| pending.finished()) { pending_forget = None; }
            if let Some(pending) = pending_provision.as_mut() { pending.expire(); }
            if pending_provision.as_ref().is_some_and(|pending| pending.finished()) { pending_provision = None; }
            if scan_started.is_some_and(|at|at.elapsed()>Duration::from_secs(15)){
                scan_started = None;
                observer.set_fields(public, [
                    ("scanning", json!(false)),
                    ("scanError", json!("Wi-Fi scan timed out. Try again.")),
                ]);
                last_status=Some(Instant::now());
            }
            let preparing=ready && hub.serial_panel_preparing(public.lock().unwrap_or_else(|p|p.into_inner())["device"]["companionId"].as_str().unwrap_or(""), &wire.connection);
            let response_timeout=Duration::from_millis(if preparing { osg_companion_service::PANEL_PREPARATION_LEASE_MS } else { 5000 });
            if ready && scan_started.is_none() && last_status.is_some_and(|at: Instant| at.elapsed() > response_timeout)
            {
                return Err("USB companion stopped responding.".into());
            }
            if !ready && started.elapsed() > Duration::from_secs(45) {
                return Err("Device firmware did not respond.".into());
            }
            if !ready && baud_switched.elapsed() > Duration::from_secs(2) {
                let baud = if port.baud == 115200 { 921600 } else { 115200 };
                nonce.clear();
                drop(port);
                port = open(baud, wake.clone())?;
                line.clear();
                overflow = false;
                baud_switched = Instant::now();
                probe_framing_error = false;
                startup_hint_seen = false;
                last_probe = baud_switched - DISCOVERY_RETRY;
            }
            let probe_interval = if ready { LIVENESS_INTERVAL } else { DISCOVERY_RETRY };
            if last_probe.elapsed() >= probe_interval {
                // Retries on this baud share one pending discovery request.
                // A slow first response is still valid until this port is replaced.
                if ready || nonce.is_empty() {
                    nonce = uuid::Uuid::new_v4().to_string();
                }
                // Ping can prompt firmware to retry the first event if its write
                // failed. Full probes would keep an unconfirmed watch alive.
                let probe = status_probe(&nonce, status_watch.as_deref(),
                    status_watch_ready && recoverable && recovery.due(Instant::now()));
                snapshot_requested = probe["command"] == "status";
                serial_write::send_native(&mut *port.writer,port.baud,&probe,public,true)?;
                last_probe = Instant::now();
            }
            // One local command per loop; no provisioning retries.
            let action = rx.try_recv();
            if matches!(action, Ok(Action::Record(_) | Action::Provision(..) | Action::ProvisionApproved(..) | Action::Arm)) {
                if let Some(pending) = pending_forget.as_mut() { pending.interrupt(); }
                pending_forget = None;
                if let Some(pending) = pending_provision.as_mut() { pending.interrupt(); }
                pending_provision = None;
            }
            let did_action = action.is_ok();
            match action {
                Ok(Action::ForgetApproved(plan, authorize, reply)) => {
                    if !ready || provision.is_some() || pending_forget.is_some() {
                        let _ = reply.send(Err("USB companion is busy or no longer ready.".into()));
                    } else {
                        pending_forget = Some(forget_approval::PendingForget::start(plan, authorize, reply, public,
                            |value| send(&mut port, value, public)));
                    }
                }
                Ok(Action::ProvisionApproved(plan, authorize, record, reply)) => {
                    if !ready || provision.is_some() || pending_forget.is_some() || pending_provision.is_some() {
                        let _ = reply.send(Err("USB companion is busy or no longer ready.".into()));
                    } else {
                        let pending = provision_approval::PendingProvision::start(
                            plan, authorize, record, reply, public,
                            |value| send(&mut port, value, public),
                        );
                        if !pending.finished() { pending_provision = Some(pending); }
                    }
                }
                Ok(Action::Stop) => {
                    if public.lock().unwrap_or_else(|p| p.into_inner())["device"]["connectionMode"]
                        == "serial"
                    {
                        let _ = send(&mut port, &json!({"command":"stop"}),public);
                    }
                    return Ok(());
                }
                Ok(action) => {
                    if !ready {
                        observer.set(
                            public,
                            "stage",
                            json!("Wait for the device to become ready"),
                        );
                        continue;
                    }
                    match action {
                        Action::Record(v) => {
                            if v["command"] == "connect" {
                                blocked_panel = None; stopped_panel = None; recovery.reset();
                            } else if matches!(v["command"].as_str(), Some("stop" | "disarm")) {
                                let host = hub.command(&json!({"command":"companion_status"}))?;
                                let device = public.lock().unwrap_or_else(|p|p.into_inner())["device"].clone();
                                stopped_panel = assignment_hash(&host,device["companionId"].as_str().unwrap_or(""));
                                recovery.reset();
                            }
                            if v["command"]=="scan-wifi"{
                                scan_started = Some(Instant::now());
                                observer.set_fields(public, [
                                    ("scanning", json!(true)),
                                    ("scanError", Value::Null),
                                    ("networks", json!([])),
                                ]);
                            }
                            send(&mut port,&v,public)?;
                            if v["command"] == "forget" {
                                // Forget can clear the device identity. Establish it
                                // again through a correlated one-shot response.
                                status_watch = None;
                                status_watch_ready = false;
                                nonce.clear();
                                recoverable = false;
                                recovery.reset();
                                last_probe = Instant::now() - LIVENESS_INTERVAL;
                            }
                        },
                        Action::Provision(mut v, id) => {
                            if provision.is_some() {
                                observer.set(public, "stage", json!("Provisioning is already running"));
                                continue;
                            }
                            let assignment =
                                v.as_object_mut().and_then(|v| v.remove("_assignment"));
                            send(&mut port, &v,public)?;
                            provision = Some(Provisioning { companion: id, at: Instant::now(),
                                assignment, offer_request: None, authorize: None });
                            hub.observe_presence(wake.clone());
                            observer.set(public, "stage", json!("Provisioning device"));
                        }
                        Action::Arm => {
                            let status =
                                public.lock().unwrap_or_else(|p| p.into_inner())["device"].clone();
                            if status["readyForArm"] != true
                                || !last_status.is_some_and(|t: Instant| {
                                    t.elapsed() < Duration::from_millis(1500)
                                })
                            {
                                observer.set(
                                    public,
                                    "stage",
                                    json!(
                                        "Release touch and wait for a healthy panel before arming"
                                    ),
                                );
                                continue;
                            }
                            send(
                                &mut port,
                                &json!({"command":"arm","sessionId":status["sessionId"],"generation":status["generation"],"publicationHash":status["publicationHash"],"armEpoch":status["armEpoch"]}),
                                public,
                            )?;
                        }
                        Action::Stop => unreachable!(),
                        Action::ForgetApproved(..) => unreachable!(),
                        Action::ProvisionApproved(..) => unreachable!(),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => return Ok(()),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if let Some(active) = provision.as_mut() {
                let approved = if let Some(request_id) = active.offer_request.as_deref() {
                    hub.usb_provision_pairing_token(request_id, &active.companion).is_some()
                } else {
                    approve(hub, &active.companion)?
                };
                if approved {
                    if let Some(a) = active.assignment.take() {
                        let request_id = active.offer_request.as_deref();
                        let mut request = json!({"command":"companion_assign","companionId":active.companion,
                            "instanceId":a["instanceId"],"publicationHash":a["publicationHash"]});
                        if let Some(authorize) = active.authorize.as_ref() {
                            let mut invoked = false;
                            authorize(&mut || {
                                if invoked { return Err("USB setup assignment was already admitted.".into()); }
                                invoked = true;
                                let token = hub.usb_provision_pairing_token(request_id.unwrap_or(""), &active.companion)
                                    .ok_or("The paired companion changed before its panel assignment.")?;
                                request["expectedHostToken"] = json!(token);
                                hub.command(&request).map(|_| ())
                            })?;
                            if !invoked { return Err("USB setup assignment was not admitted.".into()); }
                        } else {
                            hub.command(&request)?;
                        }
                    }
                }
                if active.at.elapsed() > Duration::from_secs(60) {
                    observer.set(
                        public,
                        "stage",
                        json!("Setup timed out. Check Wi-Fi and listener settings, then retry."),
                    );
                    provision = None;
                    observer.set(public, "provisioning", json!(false));
                }
            }
            let feedback = wire.take_feedback()?;
            if let Some(feedback) = &feedback {
                send(&mut port, feedback, public)?;
            }
            let incoming = if probe_framing_error { None } else {
                match port.try_read() {
                    Err(error) if !ready && error == native_duplex::FRAMING_ERROR => {
                        // The wrong probe baud can produce a framing error. Keep
                        // the alternate baud deadline rather than reconnecting at
                        // the same rate indefinitely.
                        probe_framing_error = true;
                        None
                    }
                    result => result?,
                }
            };
            if let Some(bytes) = incoming {
                    for &b in bytes.iter() {
                        if b != b'\n' && b != b'\r' {
                            if line.len() < 8192 && !overflow {
                                line.push(b);
                            } else {
                                overflow = true;
                            }
                            continue;
                        }
                        if !overflow && !line.is_empty() {
                            if let Ok(v) = serde_json::from_slice::<Value>(&line) {
                                let consumed = pending_forget.as_mut().is_some_and(|pending|
                                    pending.observe(&v, public, |value| send(&mut port, value, public)));
                                if consumed {
                                    if pending_forget.as_ref().is_some_and(|pending| pending.finished()) {
                                        if pending_forget.as_ref().is_some_and(|pending| pending.confirmed()) {
                                            wire.reset(hub, "");
                                            public.lock().unwrap_or_else(|p|p.into_inner())["_usbForgetEpoch"] = json!(wire.connection);
                                            observer.notify();
                                        }
                                        pending_forget = None;
                                        // Forget changes identity. Require a newly correlated normal snapshot.
                                        status_watch = None;
                                        status_watch_ready = false;
                                        nonce.clear();
                                        recoverable = false;
                                        recovery.reset();
                                        last_probe = Instant::now() - LIVENESS_INTERVAL;
                                    }
                                    line.zeroize(); line.clear(); overflow = false;
                                    continue;
                                }
                                let consumed = pending_provision.as_mut().is_some_and(|pending|
                                    pending.observe(&v, public, |value| send(&mut port, value, public)));
                                if consumed {
                                    if pending_provision.as_ref().is_some_and(|pending| pending.finished()) {
                                        if let Some(followup) = pending_provision.as_mut().and_then(|pending| pending.take_followup()) {
                                            provision = Some(Provisioning {
                                                companion: followup.companion,
                                                at: Instant::now(),
                                                assignment: followup.assignment,
                                                offer_request: Some(followup.offer_request),
                                                authorize: Some(followup.authorize),
                                            });
                                            observer.notify();
                                        }
                                        pending_provision = None;
                                    }
                                    line.zeroize(); line.clear(); overflow = false;
                                    continue;
                                }
                                match v["type"].as_str() {
                                    // A device may speak before discovery completes. It cannot
                                    // open a Hub link before the USB capability is admitted.
                                    Some("serial-open" | "serial-close" | "serial-request") if !ready => {}
                                    Some("serial-open") => {
                                        let link = v["linkId"]
                                            .as_str()
                                            .filter(|s| s.len() <= 32 && s.starts_with("usb-"))
                                            .ok_or("Invalid USB link.")?;
                                        wire.reset(hub, link);
                                        public.lock().unwrap_or_else(|p|p.into_inner())["_usbForgetEpoch"] = json!(wire.connection);
                                    }
                                    Some("serial-close") => {
                                        if v["linkId"].as_str() == Some(&wire.link) {
                                            wire.reset(hub, "");
                                            public.lock().unwrap_or_else(|p|p.into_inner())["_usbForgetEpoch"] = json!(wire.connection);
                                        }
                                    }
                                    Some("serial-request") => {
                                        public.lock().unwrap_or_else(|p|p.into_inner())["lastWireRequest"] = v["frame"]["type"].clone();
                                        for response in wire.handle(hub, &v)? {
                                            if response["frame"]["type"] == "error" {
                                                observer.set(
                                                    public,
                                                    "lastHostError",
                                                    response["frame"]["error"].clone(),
                                                );
                                            }
                                            send(&mut port, &response,public)?;
                                        }
                                    }
                                    _ => {
                                        let current_companion = public.lock().unwrap_or_else(|p|p.into_inner())["device"]["companionId"].as_str().map(str::to_owned);
                                        let expected_companion = provision.as_ref()
                                            .map(|provision| provision.companion.as_str())
                                            .filter(|id| v["companionId"].as_str() == Some(*id))
                                            .or(current_companion.as_deref());
                                        let snapshot_nonce = if snapshot_requested { &nonce } else { "" };
                                        let snapshot = v.get("type").is_none();
                                        let foreign_recovery = snapshot && ready && recoverable && provision.is_none()
                                            && v["companionId"].as_str() != expected_companion;
                                        if !foreign_recovery && accepts_status(&v, snapshot_nonce, status_watch.as_deref(), expected_companion) {
                                            if snapshot {
                                                nonce.clear();
                                            }
                                            if !ready
                                                && expected.is_some_and(|id| {
                                                    v["companionId"] != id
                                                        || v["setupSaved"] != true
                                                        || v["connectionMode"] != "serial"
                                                })
                                            {
                                                return Err("Detected USB companion identity changed before reconnect.".into());
                                            }
                                            if snapshot && v["statusEvents"] != true {
                                                return Err(USB_STATUS_WATCH_REQUIRED.into());
                                            }
                                            let host=hub.command(&json!({"command":"companion_status"}))?;
                                            let paired = host["clients"].as_array().is_some_and(|rows| rows.iter().any(|c|c["companionId"]==v["companionId"]));
                                            let assigned=assignment_hash(&host,v["companionId"].as_str().unwrap_or(""));
                                            let cleared_error = {
                                                let mut state = public.lock().unwrap_or_else(|p|p.into_inner());
                                                let had_error = state.get("lastHostError").is_some() || state.get("deviceStatus").is_some();
                                                refresh_panel_recovery(&mut state,&v,&mut blocked_panel);
                                                had_error && state.get("lastHostError").is_none() && state.get("deviceStatus").is_none()
                                            };
                                            // A newly attached device may retain a shutdown
                                            // error. Later retries require fresh verified status,
                                            // the current assignment and transport-only failures.
                                            if ready { block_failed_panel(&host,&v,&mut blocked_panel); }
                                            let retry_allowed=panel_retry_allowed(blocked_panel.as_deref(),assigned.as_deref())
                                                && panel_retry_allowed(stopped_panel.as_deref(),assigned.as_deref());
                                            let now=Instant::now();
                                            let healthy=matches!(v["status"].as_str(),Some("live-armed"|"live-disarmed"|"awaiting-assignment"));
                                            if !retry_allowed || !paired || v["setupSaved"]!=true || v["connectionMode"]!="serial" || assigned.is_none() { recovery.reset(); }
                                            recoverable=paired && v["setupSaved"]==true && v["connectionMode"]=="serial"
                                                && assigned.is_some() && retry_allowed
                                                && (v["status"]=="offline" || recovery::transport_failure(&v));
                                            recovery.observe(now,assigned.as_deref(),recoverable,healthy);
                                            let auto_retry = ready && snapshot && recoverable && recovery.due(now)
                                                && v["companionId"].as_str() == expected_companion;
                                            if v["setupSaved"] == true && retry_allowed && (!ready || auto_retry) {
                                                if auto_retry {
                                                    // Retire the old native source before asking
                                                    // firmware for a new session and neutral baseline.
                                                    wire.reset(hub,"");
                                                    public.lock().unwrap_or_else(|p|p.into_inner())["_usbForgetEpoch"] = json!(wire.connection);
                                                    recovery.attempted(now);
                                                }
                                                let unix = std::time::SystemTime::now()
                                                    .duration_since(std::time::UNIX_EPOCH)
                                                    .map_err(|_| "Invalid PC clock.")?
                                                    .as_millis()
                                                    as u64;
                                                send(
                                                    &mut port,
                                                    &json!({"command":"connect","unixMs":unix}),
                                                    public,
                                                )?;
                                            }
                                            ready = true;
                                            status_watch_ready |= v["type"] == "status-event";
                                            last_status = Some(Instant::now());
                                            let mut safe = json!({});
                                            for key in [
                                                "firmwareVersion",
                                                "boardProfile",
                                                "status",
                                                "statusMessage",
                                                "name",
                                                "ssid",
                                                "wifiPasswordSaved",
                                                "connectionMode",
                                                "setupSaved",
                                                "companionId",
                                                "touchAvailable",
                                                "readyForArm",
                                                "sessionId",
                                                "generation",
                                                "publicationHash",
                                                "armEpoch",
                                            ] {
                                                if let Some(value) = v.get(key) {
                                                    safe[key] = value.clone();
                                                }
                                            }
                                            if let Some(operation) = safe_panel_operation(&v) {
                                                // Only scoped status reaches this path. The Hub
                                                // also checks the exact active session and generation.
                                                let _ = hub.record_serial_panel_operation(
                                                    v["companionId"].as_str().unwrap_or(""),
                                                    v["sessionId"].as_str().unwrap_or(""),
                                                    v["generation"].as_str().unwrap_or(""), &operation);
                                                safe["operation"] = operation;
                                            }
                                            if let Some(profile)=safe_render_profile(&v){safe["renderProfile"]=profile;}
                                            let stage = json!(v["statusMessage"].as_str().filter(|s| !s.is_empty() && s.len()<=191 && !s.chars().any(char::is_control)).unwrap_or(match v["status"].as_str() {
                                                    Some("live-armed") =>
                                                        "Panel connected · touch ready",
                                                    Some("live-disarmed") =>
                                                        "Waiting for the display and released touch",
                                                    Some("awaiting-assignment") =>
                                                        "Paired · assign a panel in Cockpit",
                                                    Some("error") =>
                                                        "Connection failed · check device status",
                                                    Some("pairing" | "awaiting-approval") =>
                                                        "Pairing device",
                                                    Some("authenticating" | "opening-panel") =>
                                                        "Connecting panel",
                                                    Some("panel-error") => "Panel could not load or render",
                                                    _ => "Device ready",
                                                }));
                                            let recovery_report = recovery.view(now);
                                            let stage = match &recovery_report {
                                                Some(report) if !healthy => report["message"].clone(),
                                                _ => stage,
                                            };
                                            observer.verified_status(
                                                public, safe, stage, recovery_report, status_clock_ms(), cleared_error,
                                            );
                                            hub.notify_panel_operations();
                                            if (v["setupSaved"] == true || v["status"] == "error")
                                                && provision.as_ref().is_some_and(|p| {
                                                    v["companionId"].as_str() == Some(p.companion.as_str())
                                                })
                                            {
                                                provision = None;
                                                observer.set(public, "provisioning", json!(false));
                                            }
                                            if snapshot && status_watch.is_none() {
                                                let id = uuid::Uuid::new_v4().to_string();
                                                send(&mut port, &json!({"command":"status-watch","requestId":id}), public)?;
                                                status_watch = Some(id);
                                            }
                                        } else if !snapshot_requested && accepts_status_pong(&v, &nonce, status_watch.as_deref().filter(|_| status_watch_ready)) {
                                            nonce.clear();
                                            last_status = Some(Instant::now());
                                            public.lock().unwrap_or_else(|p|p.into_inner())["_statusObservedMs"] = json!(status_clock_ms());
                                        } else if matches!(v["type"].as_str(), Some("status-event" | "status-alive"))
                                            || (v["deviceType"] == "esp32" && v.get("requestId").is_some())
                                        {
                                            // Ignore unmatched status replies before handling command diagnostics.
                                        } else if v["status"] == "wifi-networks" {
                                            scan_started=None;last_status=Some(Instant::now());
                                            observer.set_fields(public, [
                                                ("scanning", json!(false)),
                                                ("scanError", Value::Null),
                                                ("networks", v["networks"].clone()),
                                                ("stage", json!("Choose a Wi-Fi network")),
                                            ]);
                                        } else if v["status"]=="wifi-scan-failed"{
                                            scan_started = None;
                                            last_status = Some(Instant::now());
                                            observer.set_fields(public, [
                                                ("scanning", json!(false)),
                                                ("scanError", json!("The screen could not scan Wi-Fi networks. Try again or enter the network name.")),
                                            ]);
                                        } else if let Some(status) = v["status"].as_str() {
                                            if !ready && !startup_hint_seen && status == "serial-provisioning-ready" {
                                                startup_hint_seen = true;
                                                last_probe = Instant::now() - DISCOVERY_RETRY;
                                            }
                                            if matches!(status,"panel-unsupported-corrupt-or-over-budget"|"panel-load-failed"|"panel-render-failed") {
                                                let device=public.lock().unwrap_or_else(|p|p.into_inner())["device"].clone();
                                                let host=hub.command(&json!({"command":"companion_status"}))?;
                                                blocked_panel=assignment_hash(&host,device["companionId"].as_str().unwrap_or(""));
                                            }
                                            if status.len() < 96
                                                && status
                                                    .bytes()
                                                    .all(|b| b.is_ascii_lowercase() || b == b'-')
                                            {
                                                observer.set(public, "deviceStatus", json!(status));
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        line.zeroize();
                        line.clear();
                        overflow = false;
                    }
                continue;
            }
            if did_action || feedback.is_some() { continue; }
            let mut delay = probe_interval.saturating_sub(last_probe.elapsed());
            if let Some(pending) = pending_forget.as_ref() { delay = delay.min(pending.delay()); }
            if !ready {
                delay = delay.min(Duration::from_secs(45).saturating_sub(started.elapsed()))
                    .min(Duration::from_secs(2).saturating_sub(baud_switched.elapsed()));
            }
            if let Some(scan) = scan_started {
                delay = delay.min(Duration::from_secs(15).saturating_sub(scan.elapsed()));
            } else if let Some(status) = last_status {
                delay = delay.min(response_timeout.saturating_sub(status.elapsed()));
            }
            if let Some(active) = &provision {
                delay = delay.min(Duration::from_secs(60).saturating_sub(active.at.elapsed()));
            }
            if let Some(pending) = pending_provision.as_ref() { delay = delay.min(pending.delay()); }
            if let Some(lease) = hub.serial_lease_remaining_ms(&wire.connection, hub.now_ms()) {
                delay = delay.min(Duration::from_millis(lease));
            }
            if let Some(pairing) = wire.pairing.delay() { delay = delay.min(pairing); }
            wake.wait(observed, delay);
        }
    })();
    hub.disconnect_connection(&wire.connection, hub.now_ms());
    result
}
#[cfg(test)]
mod usb_status_tests;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn live_status_watch_uses_liveness_only_unless_recovery_needs_a_snapshot() {
        assert_eq!(status_probe("probe", None, false)["command"], "status");
        assert_eq!(status_probe("probe", Some("watch"), true)["command"], "status");
        let ping = status_probe("probe", Some("watch"), false);
        assert_eq!(ping, json!({"command":"status-ping","requestId":"probe","watchId":"watch"}));
        let pong = json!({"type":"status-alive","requestId":"probe","watchId":"watch"});
        assert!(accepts_status_pong(&pong, "probe", Some("watch")));
        assert!(!accepts_status_pong(&pong, "old", Some("watch")));
        assert!(!accepts_status_pong(&pong, "probe", Some("old")));
        assert!(!accepts_status_pong(&pong, "probe", None));
        assert!(!accepts_status(&pong, "probe", Some("watch"), Some("screen")));
    }

    #[test]
    fn status_events_require_the_current_watch_and_companion_identity() {
        let mut frame = json!({"protocolVersion":2,"deviceType":"esp32","type":"status-event",
            "requestId":"watch","companionId":"screen"});
        assert!(accepts_status(&frame, "probe", Some("watch"), Some("screen")));
        assert!(!accepts_status(&frame, "probe", Some("old"), Some("screen")));
        assert!(!accepts_status(&frame, "probe", Some("watch"), Some("other")));
        assert!(!accepts_status(&frame, "probe", None, Some("screen")));
        assert!(!accepts_status(&frame, "probe", Some("watch"), None));
        frame["deviceType"] = json!("other");
        assert!(!accepts_status(&frame, "probe", Some("watch"), Some("screen")));
        frame["deviceType"] = json!("esp32");
        frame.as_object_mut().unwrap().remove("type");
        assert!(!accepts_status(&frame, "probe", Some("watch"), Some("screen")));
        frame["requestId"] = json!("probe");
        assert!(accepts_status(&frame, "probe", Some("watch"), Some("screen")));
    }
    #[test]
    fn terminal_operation_blocks_automatic_retry_only_for_its_exact_assignment() {
        let hash=format!("sha256:{}","a".repeat(64));
        let host=json!({"instances":[{"companionId":"screen","instanceId":"panel","publicationHash":hash}]});
        let device=json!({"companionId":"screen","sessionId":"session","generation":"1","operation":{
            "instanceId":"panel","publicationHash":hash,"sessionId":"session","generation":"1",
            "phase":"failed","errorCode":"baseline-failed","retryable":true,"attemptId":1}});
        let mut blocked=None;
        block_failed_panel(&host,&device,&mut blocked);
        assert!(!panel_retry_allowed(blocked.as_deref(),Some(&hash)));
        assert!(panel_retry_allowed(blocked.as_deref(),Some("different-panel")));
        for (field,value) in [("instanceId","other-panel"),("sessionId","old-session")] {
            let mut stale=device.clone();stale["operation"][field]=json!(value);
            let mut untouched=None;block_failed_panel(&host,&stale,&mut untouched);
            assert!(untouched.is_none());
        }
        let mut other=device;other["companionId"]=json!("another-screen");
        let mut untouched=None;block_failed_panel(&host,&other,&mut untouched);assert!(untouched.is_none());
    }
    #[test]
    fn usb_request_failure_retries_without_rejecting_the_assigned_panel() {
        let hash=format!("sha256:{}","a".repeat(64));
        let host=json!({"instances":[{"companionId":"screen","instanceId":"panel","publicationHash":hash}]});
        let mut device=json!({"companionId":"screen","sessionId":"session","generation":"1","operation":{
            "instanceId":"panel","publicationHash":hash,"sessionId":"session","generation":"1",
            "phase":"failed","errorCode":"request-failed","retryable":true,"attemptId":1}});
        let mut blocked=None;
        block_failed_panel(&host,&device,&mut blocked);
        assert!(panel_retry_allowed(blocked.as_deref(),Some(&hash)));
        blocked=Some(hash.clone());
        block_failed_panel(&host,&device,&mut blocked);
        assert!(blocked.is_none(),"Verified USB failure must release an earlier generic panel-load rejection.");
        // A persistent failure of the same panel still needs repair. Generic
        // firmware retry flags never turn content or input faults into USB retries.
        for (code,retryable) in [("request-failed",false),("invalid-panel",false),("render-failed",true),("baseline-failed",true)] {
            device["operation"]["errorCode"]=json!(code);
            device["operation"]["retryable"]=json!(retryable);
            let mut blocked=None;
            block_failed_panel(&host,&device,&mut blocked);
            assert!(!panel_retry_allowed(blocked.as_deref(),Some(&hash)),"{code}");
        }
    }
    #[test]
    fn recovered_panel_and_updated_firmware_release_stale_rejection(){
        for status in ["live-armed","live-disarmed","awaiting-assignment"]{
            let mut state=json!({"device":{"firmwareVersion":"old"},"deviceStatus":"panel-unsupported-corrupt-or-over-budget","lastHostError":"Old error"});
            let mut blocked=Some("panel-a".to_owned());
            refresh_panel_recovery(&mut state,&json!({"status":status,"firmwareVersion":"old"}),&mut blocked);
            assert!(panel_retry_allowed(blocked.as_deref(),Some("panel-a")));
            assert!(state.get("deviceStatus").is_none());
            assert!(state.get("lastHostError").is_none());
        }
        let mut state=json!({"device":{"firmwareVersion":"old"},"deviceStatus":"panel-unsupported-corrupt-or-over-budget"});
        let mut blocked=Some("panel-a".to_owned());
        refresh_panel_recovery(&mut state,&json!({"status":"error","firmwareVersion":"old"}),&mut blocked);
        assert!(!panel_retry_allowed(blocked.as_deref(),Some("panel-a")));
        refresh_panel_recovery(&mut state,&json!({"status":"error","firmwareVersion":"new"}),&mut blocked);
        assert!(panel_retry_allowed(blocked.as_deref(),Some("panel-a")));
        assert!(state.get("deviceStatus").is_none());
    }
    #[test]
    fn unsupported_panel_waits_for_an_assignment_change_before_retry(){
        assert!(panel_retry_allowed(None,Some("panel-a")));
        assert!(!panel_retry_allowed(Some("panel-a"),Some("panel-a")));
        assert!(panel_retry_allowed(Some("panel-a"),Some("panel-b")));
        assert!(panel_retry_allowed(Some("panel-a"),None));
    }
    #[test]
    fn host_errors_clear_only_after_panel_recovery(){
        for status in ["error","offline","authenticating","opening-panel"]{
            let mut state=json!({"lastHostError":"Panel missing"});
            clear_recovered_error(&mut state,Some(status));
            assert!(state["lastHostError"].is_string());
        }
        for status in ["live-armed","live-disarmed","awaiting-assignment"]{
            let mut state=json!({"lastHostError":"Panel missing","connected":true});
            clear_recovered_error(&mut state,Some(status));
            assert!(state.get("lastHostError").is_none());
            assert_eq!(state["connected"],true);
        }
    }
    #[test]
    fn serial_panels_keep_independent_workers_and_targeted_release(){
        let manager=Manager::default();
        let (tx5,rx5)=mpsc::sync_channel(8);let (tx6,rx6)=mpsc::sync_channel(8);
        for (port,tx) in [("COM5",tx5),("COM6",tx6)]{
            manager.links.lock().unwrap().insert(port.into(),Link{forget_fence:Arc::new(Mutex::new(true)),port:port.into(),tx,wake:Arc::default(),state:Arc::new(Mutex::new(json!({"port":port,"connected":true}))),join:None});
        }
        *manager.selected.lock().unwrap()=Some("COM5".into());
        manager.record(json!({"command":"status"})).unwrap();
        assert!(matches!(rx5.try_recv(),Ok(Action::Record(_))));assert!(rx6.try_recv().is_err());
        *manager.selected.lock().unwrap()=Some("COM6".into());
        manager.record(json!({"command":"scan-wifi"})).unwrap();
        assert!(matches!(rx6.try_recv(),Ok(Action::Record(_))));assert!(rx5.try_recv().is_err());
        assert_eq!(manager.status()["devices"].as_array().unwrap().len(),2);
        manager.release_port("COM6");
        assert!(matches!(rx6.try_recv(),Ok(Action::Stop)));assert!(rx5.try_recv().is_err());
        assert_eq!(manager.statuses().len(),1);assert_eq!(manager.statuses()[0]["port"],"COM5");
        manager.shutdown();assert!(matches!(rx5.try_recv(),Ok(Action::Stop)));
    }
    #[test]
    fn companion_targeting_never_uses_another_selected_usb_device() {
        let manager=Manager::default(); let (tx5,rx5)=mpsc::sync_channel(8); let (tx8,rx8)=mpsc::sync_channel(8);
        for (port,companion,tx) in [("COM5","waveshare",tx5),("COM8","sunton",tx8)] {
            manager.links.lock().unwrap().insert(port.into(),Link{forget_fence:Arc::new(Mutex::new(true)),port:port.into(),tx,wake:Arc::default(),state:Arc::new(Mutex::new(json!({"connected":true,"ready":true,"device":{"companionId":companion}}))),join:None});
        }
        *manager.selected.lock().unwrap()=Some("COM5".into());
        manager.record_for(Some("sunton"),json!({"command":"disarm"})).unwrap();
        assert!(matches!(rx8.try_recv(),Ok(Action::Record(value)) if value["command"]=="disarm"));
        assert!(rx5.try_recv().is_err());
        assert!(manager.record_for(Some("missing"),json!({"command":"connect"})).is_err());
        assert!(rx5.try_recv().is_err()); assert!(rx8.try_recv().is_err());
        let link=manager.links.lock().unwrap().get("COM8").unwrap().state.clone(); link.lock().unwrap()["connected"]=json!(false);
        assert!(manager.record_for(Some("sunton"),json!({"command":"connect"})).is_err());
        assert!(rx5.try_recv().is_err()); assert!(rx8.try_recv().is_err());
    }
    #[test]
    fn usb_renderer_metadata_matches_its_nonce_bound_firmware_identity(){
        let fixtures:Value=serde_json::from_str(include_str!("../../../apps/companion-esp32/test/render-profiles.json")).unwrap();
        let profile=fixtures["valid"][0].clone();let mut device=json!({"firmwareVersion":profile["firmwareVersion"],"boardProfile":profile["boardProfile"],"renderProfile":profile});
        assert!(safe_render_profile(&device).is_some());
        for (key,value) in [("firmwareVersion",json!("older")),("boardProfile",json!("other"))]{let mut wrong=device.clone();wrong[key]=value;assert!(safe_render_profile(&wrong).is_none());}
        device["renderProfile"]["limits"]["fontSize"]=json!(4096);assert!(safe_render_profile(&device).is_none());
        assert!(safe_render_profile(&json!({})).is_none());
    }
    #[test]
    fn panel_diagnostics_are_bounded_and_exact_session_bound() {
        let hash=format!("sha256:{}","a".repeat(64));
        let mut device=json!({"sessionId":"session","generation":"1","operation":{"instanceId":"instance","publicationHash":hash,
            "sessionId":"session","generation":"1","phase":"downloading","completedBytes":12,"totalBytes":24,"cacheHits":1,"cacheMisses":1}});
        assert!(safe_panel_operation(&device).is_some());
        device["operation"]["sessionId"]=json!("old-session"); assert!(safe_panel_operation(&device).is_none());
        device["operation"]["sessionId"]=json!("session"); device["operation"]["phase"]=json!("failed");
        assert!(safe_panel_operation(&device).is_none());
        device["operation"]["errorCode"]=json!("cache_full"); device["operation"]["retryable"]=json!(false);
        assert!(safe_panel_operation(&device).is_some());
        device["operation"]["completedBytes"]=json!(25); assert!(safe_panel_operation(&device).is_none());
    }
    #[test]
    fn flash_selection_requires_the_same_enumerated_usb_device() {
        let original=json!({"port":"COM6","vid":0x1a86,"pid":0x7523,"serial":"screen"});
        assert!(same_usb_candidate(&original,&original));
        for (key,value) in [("port",json!("COM7")),("vid",json!(0x303a)),("pid",json!(1)),("serial",json!("other"))] {
            let mut changed=original.clone();
            changed[key]=value;
            assert!(!same_usb_candidate(&original,&changed));
        }
    }
    #[test]
    fn firmware_cancel_only_accepts_the_boot_wait_and_retains_completion() {
        let (send, receive) = mpsc::channel();
        let manager = Manager::with_observers(Arc::new(move |state| {
            send.send(state.clone()).unwrap();
        }), || {}, || {});
        let hub = Hub::new("flash-test-host".into(), Arc::new(osg_companion_service::NullSourceSink));
        let port = format!("missing-firmware-fixture-{}", uuid::Uuid::new_v4());
        assert!(manager.cancel_firmware_wait().is_err());
        *manager.flash_state.lock().unwrap()=json!({"flashing":true,"waitingForBoot":true});
        assert_eq!(manager.attach(&port, hub.clone()).unwrap_err(), "Wait for firmware installation to finish.");
        assert!(receive.try_recv().is_err());
        manager.cancel_firmware_wait().unwrap();
        assert_eq!(manager.status()["cancelRequested"],true);
        assert_eq!(receive.try_recv().unwrap()["cancelRequested"], true);
        manager.flash_state.lock().unwrap()["waitingForBoot"]=json!(false);
        assert!(manager.cancel_firmware_wait().is_err());
        *manager.flash_state.lock().unwrap()=json!({"flashing":false,"flashCancelled":true});
        assert_eq!(manager.status()["flashCancelled"],true);
        assert!(manager.attach(&port, hub.clone()).is_err());
        assert_eq!(receive.try_recv().unwrap(), Value::Null);
        assert!(manager.attach(&port, hub).is_err());
        assert!(receive.try_recv().is_err());
    }
    #[test]
    fn releasing_a_link_notifies_only_when_a_link_was_present() {
        let (send, receive) = mpsc::channel();
        let manager = Manager::with_observers(Arc::new(|_| {}), move || {
            send.send(()).unwrap();
        }, || {});
        let (tx, _rx) = mpsc::sync_channel(1);
        let port = "fixture";
        manager.links.lock().unwrap().insert(port.into(), Link {
            forget_fence: Arc::new(Mutex::new(true)),
            port: port.into(),
            tx,
            wake: Arc::default(),
            state: Arc::new(Mutex::new(json!({"connected":true}))),
            join: None,
        });
        manager.release_port(port);
        receive.try_recv().unwrap();
        assert!(manager.statuses().is_empty());
        manager.release_port(port);
        assert!(receive.try_recv().is_err());
    }

    #[test]
    fn missing_port_reports_start_and_terminal_failure_for_the_same_operation() {
        let (send, receive) = mpsc::channel();
        let manager = Manager::with_observers(Arc::new(move |state| {
            send.send(state.clone()).unwrap();
        }), || {}, || {});
        let port = format!("missing-firmware-fixture-{}", uuid::Uuid::new_v4());
        let firmware = [(0, 0xe9), (0x8000, 0), (0x10000, 0xe9)]
            .map(|(offset, byte)| OwnedFirmwareSegment { offset, bytes: vec![byte] });
        manager.flash_owned_options_preserving(
            &port, firmware.into(), FirmwareTarget::Esp32s3, false, false,
        ).unwrap();
        let start = receive.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(start["flashing"], true);
        let failed = receive.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(failed["flashId"], start["flashId"]);
        assert_eq!(failed["flashing"], false);
        assert!(failed["flashError"].is_string());
    }

    #[test]
    fn flash_errors_remain_available_for_the_installer_until_an_explicit_retry() {
        let manager=Manager::default();
        let hub=Hub::new("test-host".into(),Arc::new(osg_companion_service::NullSourceSink));
        *manager.flash_state.lock().unwrap()=json!({"connected":false,"flashing":false,"flashError":"Download mode required","stage":"Firmware installation failed"});
        manager.reconnect_detected(&hub).unwrap();
        assert_eq!(manager.status()["flashError"],"Download mode required");
    }

    #[test]
    fn chunks_are_bounded_and_digest_matches() {
        let value = json!({"ok":true,"data":"x".repeat(16000)});
        let frames = reply_frames(&value).unwrap();
        assert_eq!(frames.first().unwrap()["type"], "transfer-start");
        let bytes: Vec<u8> = frames
            .iter()
            .filter(|v| v["type"] == "transfer-chunk")
            .flat_map(|v| STANDARD.decode(v["base64"].as_str().unwrap()).unwrap())
            .collect();
        assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), value);
        assert_eq!(
            frames[0]["sha256"],
            format!("sha256:{:x}", Sha256::digest(&bytes))
        );
        for frame in frames {
            assert!(serde_json::to_vec(&frame).unwrap().len() < 4096);
        }
    }
    #[test]
    fn oversize_panel_returns_an_error() {
        assert_eq!(
            reply_frames(&json!({"data":"x".repeat(40000)})).unwrap()[0]["ok"],
            false
        );
    }
    #[test]
    fn pairing_is_bound_to_usb_identity_and_sequences() {
        let hub = Hub::new(
            "test-host".into(),
            Arc::new(osg_companion_service::NullSourceSink),
        );
        let offer = hub
            .command(&json!({"command":"companion_pair_offer"}))
            .unwrap();
        let mut wire = Wire::new(Arc::default());
        wire.reset(&hub, "usb-test");
        let pair = json!({"type":"serial-request","linkId":"usb-test","requestId":"1","frame":{"type":"pair","secret":offer["secret"],"companionId":"test-screen","name":"Test screen"}});
        let pending = wire.handle(&hub, &pair).unwrap()[0]["frame"].clone();
        assert_eq!(pending["type"], "pair-pending");
        assert!(!approve(&hub, "different-screen").unwrap());
        assert!(approve(&hub, "test-screen").unwrap());
        let poll = json!({"type":"serial-request","linkId":"usb-test","requestId":"2","frame":{"type":"pair-status","requestId":pending["requestId"],"secret":offer["secret"]}});
        let paired = wire.handle(&hub, &poll).unwrap()[0]["frame"].clone();
        assert_eq!(paired["type"], "paired");
        let auth = json!({"type":"serial-request","linkId":"usb-test","requestId":"3","frame":{"type":"auth","token":paired["token"]}});
        assert_eq!(
            wire.handle(&hub, &auth).unwrap()[0]["frame"]["type"],
            "authenticated"
        );
        assert!(wire.handle(&hub, &auth).is_err());
        let old = wire.connection.clone();
        wire.reset(&hub, "usb-new");
        assert_ne!(wire.connection, old);
        assert!(wire.handle(&hub, &auth).is_err());
        let mut fresh = auth;
        fresh["linkId"] = json!("usb-new");
        fresh["requestId"] = json!("1");
        fresh["pushAssignments"] = json!(true);
        let authenticated = wire.handle(&hub, &fresh).unwrap();
        assert_eq!(authenticated[0]["frame"]["type"], "authenticated");
        assert_eq!(authenticated[0]["frame"]["assignmentsPush"], true);
        let idle = wire.take_feedback().unwrap().unwrap();
        assert_eq!(idle["frame"]["type"], "assignments-event");
        assert_eq!(idle["frame"]["assignments"], json!([]));

        let fixture: Value = serde_json::from_str(include_str!("../../../apps/companion-esp32/test/live-publication.json")).unwrap();
        let hash = &fixture["publicationHash"];
        hub.retain_legacy_test_fixture(serde_json::from_value(json!({"canonicalDocument":fixture["canonicalDocument"],
            "publicationHash":hash,"capabilityFingerprint":fixture["capabilityFingerprint"],"assets":[]})).unwrap()).unwrap();
        hub.command(&json!({"command":"companion_assign","instanceId":"usb-panel","companionId":"test-screen","publicationHash":hash})).unwrap();
        let pushed = wire.take_feedback().unwrap().unwrap();
        assert_eq!(pushed["linkId"], "usb-new");
        assert_eq!(pushed["frame"]["assignments"][0]["instanceId"], "usb-panel");
        assert!(wire.take_feedback().unwrap().is_none());
        let mut request = json!({"type":"serial-request","linkId":"usb-new","requestId":"2","frame":{"type":"open","instanceId":"usb-panel"}});
        let open = wire.handle(&hub, &request).unwrap()[0]["frame"].clone();
        assert_eq!(open["type"], "session-open");
        let mut frame = json!({"version":1,"type":"heartbeat","clientId":open["clientId"],"sessionId":open["sessionId"],
            "generation":open["generation"],"publicationHash":hash,"sequence":"1"});
        request["requestId"] = json!("3");
        request["frame"] = frame.clone();
        request["pushFeedback"] = json!(true);
        let response = wire.handle(&hub, &request).unwrap();
        assert_eq!(response[0]["frame"]["ok"], true, "{response:?}");
        assert_eq!(response[0]["frame"]["feedbackPush"], true);
        let active_assignment = wire.take_feedback().unwrap().unwrap();
        assert_eq!(active_assignment["frame"]["assignments"][0]["instanceId"], "usb-panel");
        let event = wire.take_feedback().unwrap().unwrap();
        assert_eq!(event["command"], "serial-feedback");
        assert_eq!(event["linkId"], "usb-new");
        assert_eq!(event["frame"]["feedback"]["mode"], "snapshot");
        assert!(wire.take_feedback().unwrap().is_none());
        frame["sequence"] = json!("2");
        request["requestId"] = json!("4");
        request["frame"] = frame;
        let ack = wire.handle(&hub, &request).unwrap();
        assert_eq!(ack[0]["frame"]["type"], "ack");
        assert!(ack[0]["frame"].get("feedback").is_none());
        hub.command(&json!({"command":"companion_unassign","instanceId":"usb-panel"})).unwrap();
        let removed = wire.take_feedback().unwrap().unwrap();
        assert_eq!(removed["frame"]["assignments"], json!([]));
        assert!(wire.take_feedback().unwrap().is_none());
        wire.reset(&hub, "usb-reconnected");
        assert!(wire.take_feedback().unwrap().is_none());
    }
}

#[cfg(test)]
#[path = "flash_approval_tests.rs"]
mod flash_approval_tests;
