//! Native input service shared by desktop and browser development transports.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
mod capture;
mod cached_sources;
pub mod inventory;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
pub mod registry;
pub mod stream;
pub mod visibility;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
mod windows_caps;
#[cfg(windows)]
mod windows_inventory;
#[cfg(windows)]
mod windows_receive;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
mod hid;
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub use hid::HidRecordingDiscard;
#[cfg(target_os = "linux")]
use capture::linux::Wake as CaptureWake;
#[cfg(target_os = "macos")]
use capture::macos::Wake as CaptureWake;
#[cfg(windows)]
use windows::Wake as CaptureWake;
use registry::{Registry, SavedSource};
use serde_json::Value;

#[cfg(feature = "test-support")]
mod reassignment_fixture;
use std::{
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
};
const MAX_SETTINGS: u64 = 1_048_576;
pub const CONTROLLER_FORGET_OUTCOME_UNCERTAIN: &str = "Controller forget outcome uncertain. Inspect the current controller inventory before retrying.";
fn validate_saved(saved: &Vec<SavedSource>) -> Result<(), String> {
    Registry::default().restore(saved.clone())
}
mod vjoy_debug;
pub use vjoy_debug::run_vjoy_debug_helper;
pub struct ControllerService {
    vjoy_debug: vjoy_debug::Service,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    hid: hid::Service,
    registry: Arc<Mutex<Registry>>,
    clock: stream::Clock,
    stop: Arc<AtomicBool>,
    worker: Mutex<Option<JoinHandle<()>>>,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    capture_wake: Option<Arc<CaptureWake>>,
    store: Option<osg_persistence::Repository<Vec<SavedSource>>>,
    persistence: Mutex<()>,
    storage_valid: bool,
    visibility: visibility::service::Service,
}
impl ControllerService {
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn prepare_hid_recording_discard(
        &self,
        request: &Value,
    ) -> Result<HidRecordingDiscard, String> {
        if self.stop.load(Ordering::Acquire) {
            return Err("Controller service has stopped.".into());
        }
        self.hid.prepare_hid_recording_discard(request)
    }

    #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
    pub fn discard_approved_hid_recording(
        &self,
        plan: HidRecordingDiscard,
        admit: impl FnOnce() -> Result<(), String>,
    ) -> Result<Value, String> {
        if self.stop.load(Ordering::Acquire) {
            return Err("Controller service has stopped.".into());
        }
        self.hid.discard_approved_hid_recording(plan, admit)
    }

    pub fn release_hid_client(&self, client: &str) {
        self.vjoy_debug.release_client(client);
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        self.hid.release_client(client);
    }

    /// Capture all retained metadata atomically; unlike UI pages, this cannot
    /// mix different connection generations between list and inspect calls.
    pub fn resource_inventory(&self) -> registry::ResourceInventory {
        self.registry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .resource_inventory()
    }
    /// Persist the identities before the resource worker publishes durable bindings to them.
    pub fn authoritative_resource_inventory(&self) -> Result<registry::ResourceInventory, String> {
        let _writer = self.persistence.lock().unwrap_or_else(|p| p.into_inner());
        if !self.storage_valid {
            return Err("Remembered controller settings could not be loaded; retained inventory is preserved.".into());
        }
        let inventory = self.resource_inventory();
        // Capture may add sources while SQLite commits. Save includes all identities
        // in this snapshot because explicit metadata edits share the writer lock.
        self.save_locked()?;
        Ok(inventory)
    }

    /// Wake the native resource catalogue owner on committed controller metadata.
    pub fn watch_resource_inventory(&self, wake: &Arc<osg_streams::NativeWake>) -> Result<(), String> {
        self.registry.lock().unwrap_or_else(|error| error.into_inner()).watch_resource_inventory(wake)
    }

    pub fn new(path: Option<PathBuf>, native: bool) -> Self {
        Self::start(path, native, false)
    }
    /// Explicit read-only qualification tool; never called by ordinary desktop startup.
    pub fn qualification_probe() -> Self {
        Self::start(None, true, true)
    }
    fn start(path: Option<PathBuf>, native: bool, probe: bool) -> Self {
        let mut registry = Registry::default();
        let storage = path
            .as_ref()
            .map(|path| {
                let db = osg_persistence::Database::for_namespace(path)?;
                osg_persistence::Repository::new(
                    db,
                    "controllers",
                    "identities",
                    MAX_SETTINGS as usize,
                    validate_saved,
                )
            })
            .transpose();
        let loaded = storage
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|store| {
                store.as_ref().map_or(Ok(vec![]), |store| {
                    store.load().map(|saved| saved.unwrap_or_default())
                })
            })
            .and_then(|saved| registry.restore(saved));
        let storage_valid = loaded.is_ok();
        if let Err(error) = loaded {
            registry.set_diagnostic(format!("Remembered controllers could not be loaded; settings will not be overwritten: {error}"));
        }
        let clock = registry.capture_clock();
        let registry = Arc::new(Mutex::new(registry));
        let stop = Arc::new(AtomicBool::new(false));
        let suppression = visibility::suppression::Control::default();
        let enabled = native
            && (cfg!(windows) || (probe && cfg!(any(target_os = "linux", target_os = "macos"))));
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let capture_wake = if enabled {
            match CaptureWake::new() {
                Ok(wake) => Some(Arc::new(wake)),
                Err(error) => {
                    let mut r = registry.lock().unwrap_or_else(|p| p.into_inner());
                    r.set_backend_state("unavailable", error);
                    None
                }
            }
        } else {
            None
        };
        let mut visibility = visibility::service::Service::new(
            path.as_ref()
                .and_then(|path| path.parent())
                .map(|path| path.to_path_buf()),
            registry.clone(),
        )
        .with_suppression(suppression.clone());
        if native && !probe && !cfg!(test) {
            visibility.startup_self_access();
        }
        registry.lock().unwrap_or_else(|p| p.into_inner())
            .set_inventory_self_access(visibility.self_access_status().clone());
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        let enabled = enabled && capture_wake.is_some();
        let worker = if enabled {
            let shared = registry.clone();
            let stopped = stop.clone();
            let suppression = suppression.clone();
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            let wake = capture_wake
                .as_ref()
                .expect("enabled capture has wake event")
                .clone();
            match std::thread::Builder::new()
                .name("controller-input".into())
                .spawn(move || {
                    // The native worker exits after a panic. Its callback state
                    // is dropped and never used to resume capture.
                    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        native_run(
                            shared.clone(),
                            stopped,
                            suppression,
                            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
                            wake,
                        )
                    }))
                    .unwrap_or_else(|_| Err("Controller capture stopped unexpectedly.".into()));
                    let mut r = shared.lock().unwrap_or_else(|p| p.into_inner());
                    r.disconnect_all();
                    match result {
                        Ok(()) => r.set_backend_status("stopped"),
                        Err(e) => {
                            r.set_backend_state("unavailable", e);
                        }
                    }
                }) {
                Ok(worker) => Some(worker),
                Err(error) => {
                    let mut r = registry.lock().unwrap_or_else(|p| p.into_inner());
                    r.set_backend_state("unavailable", format!("Cannot start controller capture: {error}"));
                    None
                }
            }
        } else {
            None
        };
        if !enabled {
            let mut r = registry.lock().unwrap_or_else(|p| p.into_inner());
            let diagnostic = if r.diagnostic.is_empty() {
                "Native controller capture is not qualified on this platform yet. The read-only qualification probe is available separately; ordinary capture stays disabled.".into()
            } else { r.diagnostic.clone() };
            r.set_backend_state("unavailable", diagnostic);
        }
        Self {
            vjoy_debug: vjoy_debug::Service::new(native),
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            hid: hid::Service::new(native, path.as_deref()),
            registry,
            clock,
            stop,
            visibility,
            worker: Mutex::new(worker),
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            capture_wake,
            store: storage.ok().flatten(),
            persistence: Mutex::new(()),
            storage_valid,
        }
    }
    fn save(&self) -> Result<(), String> {
        let _guard = self.persistence.lock().unwrap_or_else(|p| p.into_inner());
        self.save_locked()
    }

    fn save_locked(&self) -> Result<(), String> {
        let Some(store) = &self.store else {
            return if self.storage_valid {
                Ok(())
            } else {
                Err("Repair controller persistence before saving.".into())
            };
        };
        if !self.storage_valid {
            return Err("Repair the existing controller settings before saving changes.".into());
        }
        let saved = {
            let r = self.registry.lock().unwrap_or_else(|p| p.into_inner());
            if !r.dirty {
                return Ok(());
            }
            r.saved()
        };
        store.save(&saved)?;
        let mut r = self.registry.lock().unwrap_or_else(|p| p.into_inner());
        r.dirty = r.saved() != saved;
        Ok(())
    }
    fn edit(&self, request: &Value) -> Result<Value, String> {
        let _writer = self.persistence.lock().unwrap_or_else(|p| p.into_inner());
        if !self.storage_valid {
            return Err("Repair controller persistence before editing remembered metadata.".into());
        }
        let before = self
            .registry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        let mut staged = before.clone();
        let id = request["sourceId"].as_str().unwrap_or("");
        match request["command"].as_str().unwrap_or("") {
            "controller_update" => staged.update(
                id,
                request["name"].as_str().unwrap_or(""),
                request["role"].as_str().unwrap_or(""),
            )?,
            "controller_forget" => {
                if let Some(expected) = request.get("expectedInventoryHash") {
                    before.check_forget(id, expected)?;
                }
                staged.forget(id)?
            }
            "controller_reassign" => {
                if let Some(expected) = request.get("expectedInventoryHash") {
                    before.check_reassignment(id, request["observedId"].as_str().unwrap_or(""), expected)?;
                }
                staged.reassign(id, request["observedId"].as_str().unwrap_or(""))?
            }
            _ => return Err("Unknown controller edit.".into()),
        }
        if let Some(store) = &self.store {
            store.save(&staged.saved())?;
        }
        let mut r = self.registry.lock().unwrap_or_else(|p| p.into_inner());
        r.commit_metadata(&before, &staged);
        let mut result = if request["command"] == "controller_forget" {
            r.forget_receipt(id)?
        } else {
            r.inspect(id, 0)?
        };
        drop(r);
        result["selfAccess"] = serde_json::json!(self.visibility.self_access_status());
        Ok(result)
    }
    pub fn request(&self, request: &Value) -> Result<Value, String> {
        if self.stop.load(Ordering::Acquire) {
            return Err("Controller service has stopped.".into());
        }
        let command = request["command"]
            .as_str()
            .ok_or("Missing controller command.")?;
        if command.starts_with("controller_vjoy_debug_") {
            return self.vjoy_debug.request(command, request);
        }
        if command.starts_with("controller_hid_") {
            #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
            return self.hid.request(command, request);
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            return Err("Generic HID receiver is unavailable on this platform.".into());
        }
        if command.starts_with("controller_visibility_") {
            return self.visibility.request(request);
        }
        if command == "controller_reassign_preview" {
            if !self.storage_valid {
                return Err("Repair controller persistence before inspecting reassignment evidence.".into());
            }
            return self.registry.lock().unwrap_or_else(|p| p.into_inner()).reassignment_preview(
                request["sourceId"].as_str().unwrap_or(""), request["observedId"].as_str().unwrap_or(""));
        }
        if command == "controller_forget_preview" {
            if !self.storage_valid {
                return Err("Repair controller persistence before inspecting forget evidence.".into());
            }
            return self.registry.lock().unwrap_or_else(|p| p.into_inner()).forget_preview(
                request["sourceId"].as_str().unwrap_or(""));
        }
        if self.visibility.active()
            && matches!(
                command,
                "controller_update" | "controller_forget" | "controller_reassign"
            )
        {
            return Err("Restore visibility before editing controller identities.".into());
        }
        let id = request["sourceId"].as_str().unwrap_or("");
        let offset = match request.get("offset") {
            None => 0,
            Some(v) => v
                .as_u64()
                .filter(|v| *v <= 256)
                .ok_or("Invalid controller page.")? as usize,
        };
        if matches!(
            command,
            "controller_update" | "controller_forget" | "controller_reassign"
        ) {
            return self.edit(request);
        }
        let mut result = {
            let r = self.registry.lock().unwrap_or_else(|p| p.into_inner());
            match command {
                "controller_list" => r.list(offset),
                "controller_inspect" => r.inspect(id, offset)?,
                _ => return Err("Unknown controller command.".into()),
            }
        };
        result["selfAccess"] = serde_json::json!(self.visibility.self_access_status());
        if let Err(error) = self.save() {
            self.registry
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .set_diagnostic(format!("Controller metadata is not saved: {error}"));
            if !["controller_list", "controller_inspect"].contains(&command) {
                return Err(error);
            }
        }
        Ok(result)
    }
    /// Capture and pin a typed owner boundary, then await the preview worker and
    /// subscribe after releasing the native capture mutex.
    pub fn observe<T>(&self, broker: &osg_streams::Broker, id: &str,
        action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        if self.stop.load(Ordering::Acquire) { return Err("Controller capture has stopped.".into()); }
        let observation = {
            let mut registry = self.registry.lock().unwrap_or_else(|p| p.into_inner());
            if self.stop.load(Ordering::Acquire) { return Err("Controller capture has stopped.".into()); }
            registry.prepare_observation(broker, id)?
        };
        observation.with_subscription(action)
    }
    /// Prepare one cached inventory boundary under capture ownership, then wait
    /// and subscribe after releasing it. Reports never rebuild this read model.
    pub fn observe_inventory<T>(&self, broker: &osg_streams::Broker,
        action: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
        if self.stop.load(Ordering::Acquire) { return Err("Controller capture has stopped.".into()); }
        let observation = {
            let mut registry = self.registry.lock().unwrap_or_else(|p| p.into_inner());
            if self.stop.load(Ordering::Acquire) { return Err("Controller capture has stopped.".into()); }
            registry.prepare_inventory_observation(broker)?
        };
        observation.with_subscription(action)
    }
    /// Install a wake-only selection lease before capturing its native baseline.
    pub fn watch_reports(&self, ids: &[String], wake: Arc<dyn Fn() + Send + Sync>) -> Result<stream::ReportWatch, String> {
        if self.stop.load(Ordering::Acquire) { return Err("Controller capture has stopped.".into()); }
        let mut registry = self.registry.lock().unwrap_or_else(|p|p.into_inner());
        if self.stop.load(Ordering::Acquire) { return Err("Controller capture has stopped.".into()); }
        registry.watch_reports(ids, wake)
    }
    pub fn stream_snapshot(&self, ids: &[String]) -> Result<stream::Snapshot, String> {
        if self.stop.load(Ordering::Acquire) {
            return Err("Controller capture has stopped.".into());
        }
        self.registry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stream_snapshot(ids)
    }
    pub fn stream_page(&self, session: &str, after: u64) -> stream::Page {
        self.registry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stream_page(session, after)
    }
    /// Copy only the watched sources' reports, with the full journal cursor and gap semantics.
    pub fn stream_page_for_watch(&self, session: &str, after: u64, watch: &stream::ReportWatch) -> stream::Page {
        self.registry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .stream_page_for_watch(session, after, watch)
    }
    /// Runtime admission time in the capture journal's clock domain, without
    /// taking the registry mutex or collecting a report page.
    pub fn monotonic_us(&self) -> u64 { self.clock.now_us() }
    /// Immutable clock origin and identity for native acquisition conversion.
    pub fn capture_clock(&self) -> stream::Clock { self.clock }
    pub fn watch_visibility_changes(&self, changed: Arc<dyn Fn() + Send + Sync>) {
        self.visibility.watch_changes(changed);
    }
    pub fn visibility_active(&self) -> bool {
        self.visibility.active()
    }
    pub fn vjoy_debug_active(&self) -> bool {
        self.vjoy_debug.active()
    }
    pub fn wait_game_visibility_phase(&self, owner: &str, restoring: bool, budget: std::time::Duration) -> Result<bool, String> {
        self.visibility.wait_game_phase(owner, restoring, budget)
    }
    /// Internal coordinator boundary, deliberately separate from frontend IPC.
    pub fn game_visibility(&self, operation: &str, value: &Value) -> Result<Value, String> {
        if self.stop.load(Ordering::Acquire)
            && matches!(
                operation,
                "capture" | "preflight" | "handoff_preflight" | "handoff_validate" | "start"
            )
        {
            return Err("Controller capture has stopped; game visibility cannot activate.".into());
        }
        self.visibility.game_request(operation, value)
    }
    pub fn shutdown(&self) {
        self.visibility.shutdown();
        self.stop.store(true, Ordering::Release);
        self.vjoy_debug.shutdown();
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        self.hid.shutdown();
        #[cfg(any(windows, target_os = "linux", target_os = "macos"))]
        if let Some(wake) = &self.capture_wake {
            if let Err(error) = wake.signal() {
                self.registry
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .set_diagnostic(error);
            }
        }
        if let Some(worker) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
            let _ = worker.join();
        }
        let (observations, inventory) = {
            let mut registry = self.registry.lock().unwrap_or_else(|p| p.into_inner());
            (registry.take_observation_shutdown(), registry.take_inventory_shutdown())
        };
        observations.shutdown();
        inventory.shutdown();
        let _ = self.save();
    }
    pub fn status(&self) -> Value {
        let mut result = self
            .registry
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .list(0);
        result["selfAccess"] = serde_json::json!(self.visibility.self_access_status());
        result
    }
}
impl Drop for ControllerService {
    fn drop(&mut self) {
        self.shutdown();
    }
}
fn native_run(
    shared: Arc<Mutex<Registry>>,
    stop: Arc<AtomicBool>,
    suppression: visibility::suppression::Control,
    #[cfg(any(windows, target_os = "linux", target_os = "macos"))] wake: Arc<CaptureWake>,
) -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = suppression;
        windows::run(shared, stop, wake)
    }
    #[cfg(target_os = "linux")]
    {
        capture::linux::run(shared, stop, suppression, wake)
    }
    #[cfg(target_os = "macos")]
    {
        macos::run(shared, stop, suppression, wake)
    }
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    {
        let _ = (shared, stop, suppression);
        Err("Unsupported native capture platform.".into())
    }
}
#[cfg(test)]
mod tests;
#[cfg(test)]
mod clock_tests;
#[cfg(test)]
mod reassignment_tests;
#[cfg(test)]
mod forget_tests;

#[cfg(test)]
pub(crate) fn test_directory() -> tempfile::TempDir {
    let parent = std::env::temp_dir();
    #[cfg(unix)]
    let parent = parent
        .canonicalize()
        .expect("canonical OS temporary directory");
    tempfile::tempdir_in(parent).expect("isolated controller fixture")
}
