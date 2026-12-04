//! Supplemental system observation. No profile, acquisition or mutation is needed.
use osg_virtual_controller::vjoy::{Slot, Status};
use serde_json::{json, Value};
use crate::optional_dependencies::installed;
use std::{sync::{Arc, Mutex, Weak, atomic::{AtomicBool, Ordering}}, thread::{self, JoinHandle}, time::{SystemTime, UNIX_EPOCH}};

const TOPIC: &str = "system.inventory";
const DRIVERS_TOPIC: &str = "system.inventory.drivers";
pub(crate) const VJOY_DEMAND: &str = "system.inventory.vjoy";
const VISIBILITY_TOPIC: &str = "controllers.visibility";
#[path = "system_inventory_associations.rs"]
mod associations;
#[path = "system_inventory/vjoy_status.rs"]
mod vjoy_status;
mod driver_watch;
mod projection;
mod capabilities;
mod read_model;
pub(crate) use associations::collect as controller_associations;

pub(crate) struct Runtime {
    native: bool,
    snapshot: Mutex<Option<Snapshot>>,
    capture_gate: Mutex<()>,
    stopped: Arc<AtomicBool>,
    wake: Arc<osg_streams::NativeWake>,
    activity_wake: Mutex<Weak<osg_streams::NativeWake>>,
    worker: Mutex<Option<JoinHandle<()>>>,
    driver_changes: Arc<driver_watch::Changes>,
    vjoy_status: vjoy_status::Owner,
    publishers: Mutex<Option<Publishers>>,
    read_model: read_model::Owner,
}
struct Publishers {
    observations: crate::observations::Runtime,
    inventory: osg_streams::Publisher,
    drivers: osg_streams::Publisher,
    vjoy_demand: osg_streams::Publisher,
    visibility: osg_streams::Publisher,
}
struct Snapshot {
    value: Value,
}
impl Runtime {
    pub(crate) fn new(native: bool) -> Self {
        Self { native, snapshot: Mutex::new(None), capture_gate: Mutex::new(()),
            stopped: Arc::default(), wake: Arc::default(), activity_wake: Mutex::default(),
            worker: Mutex::new(None), driver_changes: Arc::default(),
            vjoy_status: vjoy_status::Owner::default(), publishers: Mutex::new(None), read_model: Default::default() }
    }
    pub(crate) fn start(&self, capture: impl Fn() -> bool + Send + 'static) -> Result<(), String> {
        let mut worker = self.worker.lock().unwrap_or_else(|p| p.into_inner());
        if worker.is_some() || self.stopped.load(Ordering::Acquire) {
            return Err("System inventory worker cannot start.".into());
        }
        let wake = self.wake.clone();
        let stopped = self.stopped.clone();
        let changes = self.driver_changes.clone();
        let directory = self.native.then(installed::directory).flatten();
        let handle = thread::Builder::new().name("system-inventory".into()).spawn(move || {
            wake.bind_thread(thread::current()).expect("system inventory wake has one worker");
            let mut driver_watch = directory.as_deref().and_then(|directory| changes.arm(directory, &wake));
            while !stopped.load(Ordering::Acquire) {
                let observed = wake.observed();
                if changes.needs_repair() {
                    driver_watch = directory.as_deref().and_then(|directory| changes.arm(directory, &wake));
                }
                if !capture() { break; }
                while !stopped.load(Ordering::Acquire) && wake.wait_scheduled(observed, None) {}
            }
            drop(driver_watch);
        }).map_err(|error| error.to_string())?;
        *worker = Some(handle);
        Ok(())
    }
    pub(crate) fn shutdown(&self) {
        self.stopped.store(true, Ordering::Release);
        self.wake.notify();
        self.vjoy_status.shutdown();
        if let Some(worker) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
            if worker.thread().id() != thread::current().id() { let _ = worker.join(); }
        }
    }
    pub(crate) fn observe(&self, observations: &crate::observations::Runtime) -> Result<(), String> {
        // Keep registration and capture publication in the same source order.
        let mut snapshot = self.snapshot.lock().unwrap_or_else(|p| p.into_inner());
        if !self.native && snapshot.is_none() { *snapshot = Some(Snapshot { value: projection::unsupported() }); }
        let initial = self.inventory_payload(snapshot.as_ref().map(|snapshot| &snapshot.value));
        let vjoy = capabilities::payload(snapshot.as_ref().map(|snapshot| &snapshot.value));
        let drivers = snapshot.as_ref().map(|snapshot| snapshot.value["drivers"].clone()).unwrap_or_else(|| json!({}));
        let mut slot = self.publishers.lock().unwrap_or_else(|p| p.into_inner());
        let register = |topic: &str, source: &str, audiences: Vec<&str>| observations.broker().register(osg_streams::TopicSpec {
            topic: topic.into(), source: source.into(),
            audiences: audiences.into_iter().map(str::to_owned).collect(),
        }, if topic == TOPIC { initial.clone() } else if topic == DRIVERS_TOPIC { drivers.clone() } else if topic == VJOY_DEMAND { vjoy.clone() } else { json!({}) }, observations.captured_us(), topic.into()).map_err(|error| error.to_string());
        observations.watch_reader_lifecycle(self.vjoy_status.wake.clone());
        *slot = Some(Publishers {
            observations: observations.clone(),
            inventory: register(TOPIC, "system-inventory", vec!["ui", "browser", "mcp"])?,
            drivers: register(DRIVERS_TOPIC, "system-inventory", vec!["ui", "browser", "mcp"])?,
            vjoy_demand: register(VJOY_DEMAND, "system-inventory", vec!["ui", "browser"])?,
            visibility: register(VISIBILITY_TOPIC, "controller-visibility", vec!["ui", "browser", "mcp"])?,
        });
        Ok(())
    }
    pub(crate) fn changed(&self) {
        self.wake.notify();
        self.notify_activity();
        if !self.native {
            let snapshot = self.snapshot.lock().unwrap_or_else(|p| p.into_inner());
            self.publish_inventory(snapshot.as_ref().map(|snapshot| &snapshot.value));
        }
    }
    pub(crate) fn visibility_committed(&self) {
        self.publish(VISIBILITY_TOPIC, |publishers| &publishers.visibility);
    }
    pub(crate) fn watch_activity(&self, wake: &Arc<osg_streams::NativeWake>) {
        *self.activity_wake.lock().unwrap_or_else(|p| p.into_inner()) = Arc::downgrade(wake);
        wake.notify();
    }
    fn notify_activity(&self) {
        if let Some(wake) = self.activity_wake.lock().unwrap_or_else(|p| p.into_inner()).upgrade() {
            wake.notify();
        }
    }
    pub(crate) fn wake(&self) -> &Arc<osg_streams::NativeWake> { &self.wake }
    fn publish(&self, topic: &str, select: impl FnOnce(&Publishers) -> &osg_streams::Publisher) {
        let slot = self.publishers.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(publishers) = slot.as_ref() {
            let publisher = select(publishers);
            let _ = publisher.publish_latest_state(publisher.generation(), json!({}), publishers.observations.captured_us(), topic);
        }
    }
    pub(crate) fn request(&self, request: &Value, controllers: &osg_controller_input::ControllerService, associations:impl FnOnce(&osg_controller_input::registry::ResourceInventory)->Vec<Value>) -> Result<Value, String> {
        if !request.is_object() || request.to_string().len() > 65_536
            || request.as_object().unwrap().keys().any(|key| !matches!(key.as_str(), "command" | "clientId" | "offset" | "limit" | "observedAt" | "refresh")) {
            return Err("System inventory accepts only its command, page and Cockpit client identity.".into());
        }
        if !request["clientId"].as_str().is_some_and(|id|crate::protocol::identifier(id,16,80)) {
            return Err("Missing Cockpit client identity; reload the application.".into());
        }
        let offset=request.get("offset").map_or(Ok(0),|value|value.as_u64().filter(|offset|*offset<=4096).map(|offset|offset as usize).ok_or("Invalid system inventory page."))?;
        let limit=request.get("limit").map_or(Ok(32),|value|value.as_u64().filter(|limit|*limit>0 && *limit<=32).map(|limit|limit as usize).ok_or("System inventory page limit must be 1–32."))?;
        let expected=request.get("observedAt").map(|value|value.as_u64().filter(|at|*at>0).ok_or("Invalid system inventory observation token.")).transpose()?;
        let refresh = request.get("refresh").map_or(Ok(false), |value| value.as_bool().ok_or("Invalid system inventory refresh flag."))?;
        if refresh && (expected.is_some() || offset != 0) {
            return Err("System inventory refresh requires the first unpinned page.".into());
        }
        if let Some(expected)=expected {
            let snapshot = self.snapshot.lock().unwrap_or_else(|p|p.into_inner());
            let pinned = snapshot.as_ref().filter(|snapshot| snapshot.value["observedAt"].as_u64()==Some(expected))
                .ok_or("System inventory snapshot expired; restart from its first page.")?;
            return page(&pinned.value,offset,limit);
        }
        if !refresh && self.native {
            let snapshot = self.snapshot.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(snapshot) = snapshot.as_ref() { return page(&snapshot.value, offset, limit); }
            let pending = compose(Default::default(), Err("System inventory is preparing its first snapshot.".into()), Ok((vec![],vec![])));
            return page(&pending, offset, limit);
        }
        self.refresh(controllers, associations); self.retry_inventory_projection();
        let snapshot = self.snapshot.lock().unwrap_or_else(|p| p.into_inner());
        page(&snapshot.as_ref().ok_or("System inventory is unavailable.")?.value, offset, limit)
    }
    pub(crate) fn refresh(&self, controllers: &osg_controller_input::ControllerService,
        associations: impl FnOnce(&osg_controller_input::registry::ResourceInventory) -> Vec<Value>)
    {
        // Serialize inspection, but leave published pages readable while it runs.
        let _capture = self.capture_gate.lock().unwrap_or_else(|p|p.into_inner());
        if self.stopped.load(Ordering::Acquire) { return; }
        let mut value = if self.native {
            let sources=controllers.resource_inventory();
            let associations=associations(&sources);
            let visibility = osg_controller_input::inventory::current(sources);
            let mut value=compose(visibility, osg_virtual_controller::inspection::current(), configured());
            value["controllerAssociations"]=json!(associations);
            value
        } else {
            compose(Default::default(), Ok(vec![]), Ok((vec![],vec![])))
        };
        value["drivers"] = if self.native {
            if let Some(directory) = installed::directory() {
                self.driver_changes.invalidate_versions(&directory);
            }
            installed::inspect()
        } else {
            installed::unsupported()
        };
        if let Some(issue) = self.driver_changes.issue() { value["drivers"]["observationError"] = json!(issue); }
        if value["controllerAssociations"].is_null() {value["controllerAssociations"]=json!([]);}
        self.commit(value);
        self.vjoy_status.wake.notify();
    }
    fn commit(&self, mut value: Value) {
        let mut snapshot = self.snapshot.lock().unwrap_or_else(|p|p.into_inner());
        let mut inventory_changed = true;
        let drivers_changed = snapshot.as_ref().is_none_or(|prior| prior.value["drivers"] != value["drivers"]);
        if let Some(previous) = snapshot.as_ref() {
            let captured_at = value["observedAt"].as_u64().unwrap_or(0);
            let previous_at = previous.value["observedAt"].as_u64().unwrap_or(0);
            value["observedAt"] = json!(previous_at);
            if value == previous.value { return; }
            if drivers_changed {
                inventory_changed = inventory_fields_changed(&previous.value, &value);
            }
            // Two source revisions can arrive within the same millisecond.
            let token = captured_at.max(previous_at.saturating_add(1));
            value["observedAt"] = json!(token);
        }
        let drivers = drivers_changed.then(|| value["drivers"].clone());
        let vjoy_changed = capabilities::changed(snapshot.as_ref().map(|snapshot| &snapshot.value), &value);
        *snapshot = Some(Snapshot { value });
        if inventory_changed { self.publish_inventory(snapshot.as_ref().map(|snapshot| &snapshot.value)); }
        if vjoy_changed { self.publish_vjoy_capabilities(snapshot.as_ref().map(|snapshot| &snapshot.value)); }
        if let Some(drivers) = drivers {
            let slot = self.publishers.lock().unwrap_or_else(|p|p.into_inner());
            if let Some(publishers) = slot.as_ref() {
                let _ = publishers.drivers.publish_latest_state(publishers.drivers.generation(), drivers,
                    publishers.observations.captured_us(), DRIVERS_TOPIC);
            }
        }
    }
}

fn inventory_fields_changed(previous: &Value, next: &Value) -> bool {
    let previous = previous.as_object().expect("system inventory is an object");
    let next = next.as_object().expect("system inventory is an object");
    previous.len() != next.len() || next.iter().any(|(key, value)| {
        key != "drivers" && previous.get(key) != Some(value)
    })
}
impl Drop for Runtime {
    fn drop(&mut self) { self.shutdown(); }
}
#[cfg(test)]
#[path = "system_inventory_activity_tests.rs"]
mod activity_tests;
fn page(value:&Value,offset:usize,limit:usize)->Result<Value,String> {
    let devices=value["hiddenDevices"].as_array().ok_or("Invalid native system inventory snapshot.")?;
    let associations=value["controllerAssociations"].as_array().cloned().unwrap_or_default();
    let items=devices.iter().map(|value|(false,value.clone())).chain(associations.iter().map(|value|(true,value.clone()))).collect::<Vec<_>>();
    let mut selected=items.iter().skip(offset).take(limit).cloned().collect::<Vec<_>>();
    loop {
        let next=offset+selected.len();
        let hidden=selected.iter().filter(|(association,_)|!*association).map(|(_,value)|value).collect::<Vec<_>>();
        let related=selected.iter().filter(|(association,_)|*association).map(|(_,value)|value).collect::<Vec<_>>();
        let response=json!({"observedAt":value["observedAt"],"virtualDevices":value["virtualDevices"],
            "diagnostics":value["diagnostics"],"visibilityInspected":value["visibilityInspected"],"drivers":value["drivers"],"hiddenDevices":hidden,"controllerAssociations":related,"offset":offset,"total":items.len(),
            "hiddenTotal":devices.len(),"associationTotal":associations.len(),"nextOffset":if next<items.len(){Some(next)}else{None}});
        if serde_json::to_vec(&response).map_err(|e|e.to_string())?.len()<=60_000 {return Ok(response);}
        if selected.len()<=1 {return Err("System inventory metadata exceeds the native reply budget.".into());}
        selected.pop();
    }
}
fn configured() -> Result<(Vec<Value>,Vec<String>),String> {
    #[cfg(windows)]
    {
        let inventory=osg_virtual_controller::windows_provision::NativeBackend::native(&uuid::Uuid::new_v4().to_string())?.configured_inventory()?;
        let slots=inventory.slots.into_iter().map(|slot|json!({
            "id":format!("vjoy:{}",slot.id),"name":format!("vJoy Device {}",slot.id),"slot":slot.id,"backend":"vjoy",
            "available":null,"status":"unknown","configured":true,"createdByCockpit":slot.created_by_cockpit,
            "creationOperation":slot.creation_operation,"layout":slot.layout,"diagnostics":slot.diagnostics,
            "ownerPid":null,"owner":null,
        })).collect();
        Ok((slots,inventory.diagnostics))
    }
    #[cfg(not(windows))]
    { Ok((vec![],vec![])) }
}
fn compose(visibility: osg_controller_input::inventory::Inventory, slots: Result<Vec<Slot>, String>, configured:Result<(Vec<Value>,Vec<String>),String>) -> Value {
    let mut diagnostics = visibility.diagnostics;
    // Successful SDK inspection queries every slot. Its inventory omits Missing
    // slots; only a separately known configured target can turn that absence
    // into a device row. A failed inspection leaves availability unknown.
    let inspected=slots.is_ok();
    let mut virtual_devices = match slots {
        Ok(slots) => slots.into_iter().filter(|slot|slot.status != Status::Missing).map(|slot| {
            let status = serde_json::to_value(slot.status).unwrap();
            json!({
                "id":format!("vjoy:{}",slot.id),"name":format!("vJoy Device {}",slot.id),"slot":slot.id,"backend":"vjoy",
                "available":if slot.status==Status::Unknown {None} else {Some(true)},"status":status,
                "createdByCockpit":null,"ownerPid":slot.owner_pid,"owner":slot.owner_pid.map(|pid|format!("Process {pid}")),
                "buttons":slot.buttons,"axes":slot.axes,"discreteHats":slot.discrete_hats,"continuousHats":slot.continuous_hats,
                "forceFeedback":slot.force_feedback,"diagnostics":[],
            })
        }).collect::<Vec<_>>(),
        Err(error) => {
            diagnostics.push(format!("Virtual device inventory is unavailable: {error}"));
            vec![]
        }
    };
    match configured {
        Ok((configured,issues)) => {
            diagnostics.extend(issues);
            for mut configuration in configured {
                if let Some(device)=virtual_devices.iter_mut().find(|device|device["id"]==configuration["id"]) {
                    device["configured"]=json!(true);
                    device["createdByCockpit"]=configuration["createdByCockpit"].clone();
                    device["creationOperation"]=configuration["creationOperation"].clone();
                } else {
                    if inspected {configuration["available"]=json!(false);configuration["status"]=json!("missing");}
                    virtual_devices.push(configuration);
                }
            }
        }
        Err(error)=>diagnostics.push(format!("Configured virtual device inventory is unavailable: {error}")),
    }
    json!({"observedAt":SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64,
        "virtualDevices":virtual_devices,"visibilityInspected":visibility.policy_inspected,"hiddenDevices":visibility.hidden_devices,"diagnostics":diagnostics})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::{mpsc, Arc}, time::Duration};

    #[test]
    fn worker_publishes_after_capture_and_passive_reads_do_not_inspect() {
        let runtime = Arc::new(Runtime::new(true));
        let controllers = Arc::new(osg_controller_input::ControllerService::new(None, false));
        let observations = crate::observations::Runtime::new();
        runtime.observe(&observations).unwrap();
        let mut subscription = observations.broker().subscribe("system-inventory-worker-test", "mcp", TOPIC).unwrap();
        assert_eq!(subscription.try_recv().unwrap().unwrap().revision, "1");
        let (captured, commits) = mpsc::channel();
        let source = Arc::downgrade(&runtime);
        let next_time = std::sync::atomic::AtomicU64::new(1);
        runtime.start(move || {
            let Some(source) = source.upgrade() else { return false; };
            let observed_at = next_time.fetch_add(1, Ordering::Relaxed);
            source.commit(json!({"observedAt":observed_at,"hiddenDevices":[],
                "controllerAssociations":[{"controllerId":"worker"}]}));
            captured.send(()).unwrap();
            true
        }).unwrap();
        commits.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(subscription.try_recv().unwrap().unwrap().revision, "2");
        let request = json!({"command":"system_inventory","clientId":"native-inventory-test-client"});
        let page = runtime.request(&request, &controllers, |_| panic!("Passive inventory inspected providers")).unwrap();
        assert_eq!(page["controllerAssociations"][0]["controllerId"], "worker");
        runtime.changed();
        commits.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(subscription.try_recv().unwrap().is_none(), "Unchanged capture must not publish a revision");
        runtime.shutdown();
    }

    #[test]
    fn pinned_pages_remain_readable_while_native_inspection_is_blocked() {
        let runtime = Arc::new(Runtime::new(true));
        let controllers = Arc::new(osg_controller_input::ControllerService::new(None, false));
        *runtime.snapshot.lock().unwrap() = Some(Snapshot {
            value: json!({"observedAt":1,"hiddenDevices":[],"controllerAssociations":[{"controllerId":"old"}]}),
        });
        let request = json!({"command":"system_inventory","clientId":"native-inventory-test-client"});
        let (entered, capture_entered) = mpsc::channel();
        let (release, capture_release) = mpsc::channel();
        let capture = {
            let runtime = runtime.clone();
            let controllers = controllers.clone();
            let request = request.clone();
            std::thread::spawn(move || {let mut request=request; request["refresh"]=json!(true); runtime.request(&request, &controllers, |_| {
                entered.send(()).unwrap();
                capture_release.recv().unwrap();
                vec![json!({"controllerId":"new"})]
            })})
        };
        capture_entered.recv_timeout(Duration::from_secs(2)).unwrap();
        let (sent, received) = mpsc::channel();
        let read = std::thread::spawn(move || {
            let mut pinned = request;
            pinned["observedAt"] = json!(1);
            let result = runtime.request(&pinned, &controllers, |_| panic!("Pinned read inspected providers"));
            sent.send(result).unwrap();
        });
        let old = received.recv_timeout(Duration::from_secs(2));
        release.send(()).unwrap();
        read.join().unwrap();
        let fresh = capture.join().unwrap().unwrap();
        assert_eq!(old.unwrap().unwrap()["controllerAssociations"][0]["controllerId"], "old");
        assert_eq!(fresh["controllerAssociations"][0]["controllerId"], "new");
    }
    #[test]
    fn virtual_inventory_reports_external_ownership_without_claiming_creation() {
        let slot=Slot {id:3,status:Status::Busy,owner_pid:Some(1234),buttons:16,axes:vec![],discrete_hats:0,continuous_hats:1,force_feedback:false};
        let value=compose(Default::default(),Ok(vec![slot]),Ok((vec![],vec![])));
        assert_eq!(value["virtualDevices"][0]["id"],"vjoy:3");
        assert_eq!(value["virtualDevices"][0]["status"],"busy");
        assert_eq!(value["virtualDevices"][0]["ownerPid"],1234);
        assert!(value["virtualDevices"][0]["createdByCockpit"].is_null());
    }
    #[test]
    fn inspection_failure_is_reported_as_unavailable_not_an_empty_successful_provider() {
        let value=compose(Default::default(),Err("driver unavailable".into()),Ok((vec![],vec![])));
        assert_eq!(value["virtualDevices"],json!([]));
        assert!(value["diagnostics"][0].as_str().unwrap().contains("driver unavailable"));
    }
    #[test]
    fn configured_virtual_slots_remain_visible_when_optional_sdk_is_unavailable() {
        let configured=json!({"id":"vjoy:4","name":"vJoy Device 4","status":"unknown","available":null,"configured":true,"createdByCockpit":true,"creationOperation":"verified-operation"});
        let value=compose(Default::default(),Err("driver unavailable".into()),Ok((vec![configured],vec![])));
        assert_eq!(value["virtualDevices"][0]["id"],"vjoy:4");
        assert_eq!(value["virtualDevices"][0]["createdByCockpit"],true);
        assert!(value["virtualDevices"][0]["available"].is_null());
    }
    #[test]
    fn configured_virtual_targets_preserve_sdk_missing_without_adding_unused_slots() {
        let configured=json!({"id":"vjoy:4","name":"vJoy Device 4","status":"unknown","available":null,"configured":true,"createdByCockpit":true});
        let missing=(1..=16).map(|id|Slot {id,status:Status::Missing,owner_pid:None,buttons:0,axes:vec![],discrete_hats:0,continuous_hats:0,force_feedback:false}).collect::<Vec<_>>();
        let value=compose(Default::default(),Ok(missing.clone()),Ok((vec![configured.clone()],vec![])));
        assert_eq!(value["virtualDevices"].as_array().unwrap().len(),1);
        assert_eq!(value["virtualDevices"][0]["id"],"vjoy:4");
        assert_eq!(value["virtualDevices"][0]["status"],"missing");
        assert_eq!(value["virtualDevices"][0]["available"],false);
        assert_eq!(value["virtualDevices"][0]["createdByCockpit"],true);
        // The production inspector omits all Missing slots after querying them.
        let omitted=compose(Default::default(),Ok(vec![]),Ok((vec![configured.clone()],vec![])));
        assert_eq!(omitted["virtualDevices"][0]["status"],"missing");
        let unavailable=compose(Default::default(),Err("SDK unavailable".into()),Ok((vec![configured.clone()],vec![])));
        assert_eq!(unavailable["virtualDevices"][0]["status"],"unknown");
        assert!(unavailable["virtualDevices"][0]["available"].is_null());
        let mut unknown=missing[3].clone();unknown.status=Status::Unknown;
        let uncertain=compose(Default::default(),Ok(vec![unknown]),Ok((vec![configured],vec![])));
        assert_eq!(uncertain["virtualDevices"][0]["status"],"unknown");
        assert!(uncertain["virtualDevices"][0]["available"].is_null());
    }
    #[test]
    fn hidden_inventory_pages_preserve_all_devices_within_native_transport_budget() {
        let devices=(0..100).map(|id|json!({"id":id,"ancestors":["a".repeat(4000)]})).collect::<Vec<_>>();
        let drivers = json!({"supported":true,"vjoy":{"installed":true,"version":"1.2.3.4","error":null},"hidhide":{"installed":false,"version":null,"error":null}});
        let inventory=json!({"observedAt":1,"virtualDevices":[],"hiddenDevices":devices,"diagnostics":[],"drivers":drivers});
        let mut offset=0;
        let mut count=0;
        loop {
            let response=page(&inventory,offset,32).unwrap();
            assert!(response.to_string().len()<=60_000);
            assert_eq!(response["drivers"]["vjoy"]["version"],"1.2.3.4");
            assert_eq!(response["total"],100);
            count+=response["hiddenDevices"].as_array().unwrap().len();
            let Some(next)=response["nextOffset"].as_u64() else {break;};
            assert!(next as usize>offset);
            offset=next as usize;
        }
        assert_eq!(count,100);
    }
    #[test]
    fn association_only_pages_advance_the_combined_cursor_and_tokens_cannot_mix_snapshots() {
        let value=json!({"observedAt":1,"virtualDevices":[],"hiddenDevices":[{"id":"hidden"}],"controllerAssociations":[{"controllerId":"one"},{"controllerId":"two"}],"diagnostics":[]});
        let response=page(&value,1,1).unwrap();
        assert_eq!(response["hiddenDevices"],json!([]));
        assert_eq!(response["controllerAssociations"][0]["controllerId"],"one");
        assert_eq!(response["total"],3);
        assert_eq!(response["nextOffset"],2);
        let runtime=Runtime::new(false);
        *runtime.snapshot.lock().unwrap()=Some(Snapshot { value });
        let controllers=osg_controller_input::ControllerService::new(None,false);
        let request=json!({"command":"system_inventory","clientId":"native-inventory-test-client","observedAt":1,"offset":1,"limit":1});
        assert_eq!(runtime.request(&request,&controllers, |_|panic!("Pinned pages cannot observe a new snapshot")).unwrap()["controllerAssociations"][0]["controllerId"],"one");
        let mut wrong=request;wrong["observedAt"]=json!(2);
        assert!(runtime.request(&wrong,&controllers, |_|vec![]).unwrap_err().contains("expired"));
    }
    #[test]
    fn native_snapshot_inspects_available_optional_services_without_acquiring_devices() {
        let runtime=Runtime::new(true);
        let controllers=osg_controller_input::ControllerService::new(None,false);
        let request=json!({"command":"system_inventory","clientId":"native-inventory-test-client"});
        let mut explicit=request.clone();explicit["refresh"]=json!(true);
        let value=runtime.request(&explicit,&controllers, |_|vec![json!({"controllerId":"test","gatewayId":"exact-test-evidence"})]).unwrap();
        assert!(value["observedAt"].as_u64().is_some());
        assert!(value["virtualDevices"].is_array());
        assert!(value["hiddenDevices"].is_array());
        assert!(value["controllerAssociations"].is_array());
        assert_eq!(
            value["drivers"]["supported"],
            cfg!(all(target_os = "windows", target_arch = "x86_64"))
        );
        for driver in ["vjoy","hidhide"] {
            assert!(value["drivers"][driver]["installed"].is_boolean() || value["drivers"][driver]["installed"].is_null());
            assert!(value["drivers"][driver]["version"].is_string() || value["drivers"][driver]["version"].is_null());
            assert!(value["drivers"][driver]["error"].is_string() || value["drivers"][driver]["error"].is_null());
        }
        assert_eq!(value,runtime.request(&request,&controllers, |_|panic!("Cached inspection must not observe providers again")).unwrap());
        let refreshed=runtime.request(&explicit,&controllers, |_|vec![json!({"controllerId":"new","usbKey":"replacement"})]).unwrap();
        assert!(refreshed["observedAt"].as_u64().unwrap() > value["observedAt"].as_u64().unwrap());
        assert_eq!(refreshed["controllerAssociations"][0]["usbKey"], "replacement");
        assert_eq!(refreshed,runtime.request(&request,&controllers, |_|panic!("An older caller must not replace the newer snapshot")).unwrap());
        let observations = crate::observations::Runtime::new();
        runtime.observe(&observations).unwrap();
        let mut subscription = observations.broker().subscribe("system-inventory-test", "mcp", TOPIC).unwrap();
        assert_eq!(subscription.try_recv().unwrap().unwrap().revision, "1");
        runtime.refresh(&controllers, |_| vec![]);
        assert_eq!(subscription.try_recv().unwrap().unwrap().revision, "2");
        let topology = runtime.request(&request,&controllers, |_|vec![]).unwrap();
        assert!(topology["observedAt"].as_u64().unwrap() > refreshed["observedAt"].as_u64().unwrap());
        assert_eq!(topology["controllerAssociations"],json!([]));
        for fields in [json!({"offset":4097}),json!({"offset":-1}),json!({"limit":0}),json!({"limit":33}),json!({"observedAt":0})] {
            let mut invalid=request.clone();for (key,value) in fields.as_object().unwrap(){invalid[key]=value.clone();}
            assert!(runtime.request(&invalid,&controllers, |_|vec![]).is_err());
        }
    }
}
