//! Fleet routing. Discovery never opens endpoints; each gateway owns its CDC worker.
use crate::{
    pico::PicoService,
    stm32::Stm32Service,
    transport::{Factory, NativeFactory, PortInfo},
};
use serde_json::{json, Value};
#[path = "gateways/process_monitor.rs"]
mod process_monitor;
pub(crate) use process_monitor::ProcessMonitorApproval;
#[path = "gateways/profile_samples.rs"]
mod sample_observations;
#[path = "gateways/debug_input.rs"]
mod debug_input;
#[path = "gateways/discovery_approval.rs"]
mod discovery_approval;
#[path = "gateways/game_tag_approval.rs"]
mod game_tag_approval;
#[path = "gateways/game_artwork_approval.rs"]
mod game_artwork_approval;
#[path = "gateways/retired_recovery_approval.rs"]
mod retired_recovery_approval;
mod integration_removal;
mod companion_pairing_approval;
mod companion_revocation;
mod companion_listener_approval;
mod companion_assignment_approval;
mod hid_recording_approval;
mod controller_reassignment;
mod device_history;
mod gateway_history;
mod device_cleanup_preview;
pub(crate) use device_cleanup_preview::strip_gateway_cleanup_proof;
mod device_cleanup_execution;
mod profile_selection;
mod profile_library_reset;
pub(crate) use device_cleanup_execution::CleanupExecution;
#[cfg(test)]
mod device_cleanup_execution_tests;
pub(crate) use gateway_history::gateway_history_identity;
mod gateway_module_forget;
pub(crate) use gateway_module_forget::GatewayModuleForget;
mod controller_lifecycle;
pub(crate) use controller_lifecycle::ControllerLifecyclePlan;
mod standalone_actions;
mod standalone_action_approval;
pub(crate) use standalone_action_approval::StandaloneActionApproval;
pub(crate) use controller_reassignment::{ControllerIdentityEdit, ControllerIdentityPlan};
mod usb_configuration_approval;
mod can_configuration_approval;
mod companion_firmware_approval;
mod desktop_settings_approval;
mod driver_utility;
mod driver_installer;
pub(crate) use driver_installer::DriverInstallPlan;
pub(crate) use desktop_settings_approval::DesktopSettingsApproval;

/// A metadata write may carry one already-bounded discovery artwork preview
/// (128 KiB JPEG plus its base64 and JSON envelope).
pub(crate) const GAME_METADATA_REQUEST_LIMIT: usize = 256 * 1024;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex, RwLock,
    },
};

/// Complete profile graphs have a separate budget from 64 KiB gateway commands.
pub const PROFILE_REQUEST_LIMIT: usize = osg_profiles::MAX_PROFILE_BYTES + 65_536;
/// One editor transaction includes the portable graph and exact machine-local pins.
pub const PROFILE_EDITOR_REQUEST_LIMIT: usize = osg_profiles::MAX_EDITOR_REQUEST_BYTES;
type ProfilePrepare = Arc<dyn Fn(&crate::profile_session::Candidate) -> Result<Arc<crate::profile_session::Stage>, String> + Send + Sync>;

#[path = "profile_session_panels_io.rs"]
mod profile_panels_io;
#[path = "profile_desktop_gateway.rs"]
mod profile_desktop_gateway;
pub(crate) use profile_panels_io::ProfilePanelIo;
#[path = "profile_automatic.rs"]
mod automatic;
#[path = "profile_companion_authoring_gateway.rs"]
mod companion_authoring;
#[path = "profile_companion_retention.rs"]
mod companion_retention;
#[path = "profile_retired_game_io.rs"]
mod retired_game_io;
#[path = "profile_recovery_transport.rs"]
pub(crate) mod recovery_transport;
#[path = "profile_editor_save.rs"]
mod profile_editor_save;
#[path = "profile_local_settings.rs"]
mod profile_local_settings;
#[path = "profile_panel_save.rs"]
mod profile_panel_save;
#[path = "profile_activation_progress.rs"]
mod profile_activation_progress;
#[path="activity/gateway.rs"]
mod activity_controls;

trait Adapter: Send + Sync {
    fn panel_capture(&self, _module: &str) -> Result<Arc<crate::stm32_panel_capture::Capture>, String> {
        Err("This gateway has no native panel stream.".into())
    }
    fn watch_workspace(&self,_wake:Arc<osg_streams::NativeWake>) {}
    fn watch_resource_inventory(&self, _wake: &Arc<osg_streams::NativeWake>) {}
    fn watch_publication(&self, _wake: &Arc<osg_streams::NativeWake>) {}
    fn publication_fence(&self) -> Option<crate::stm32::PublicationFence> { None }
    fn try_publication_fence(&self) -> Option<Option<crate::stm32::PublicationFence>> { Some(None) }
    fn workspace_snapshot(&self)->(Arc<Value>,BTreeMap<String,String>){(Arc::new(self.cached_state()),BTreeMap::new())}
    fn set_workspace_owned(&self,_owned:bool) {}
    fn renew_workspace_client(&self,_client:&str,_admission:Option<crate::stm32::workspace::RenewalAdmission>)->Result<Vec<String>,String>{Err("Workspace lease renewal is unsupported.".into())}
    fn retire_debug_inputs(&self, _client: &str, _generation: u64) {}
    fn publication(&self,_request:crate::stm32::PublicationRequest)->Result<crate::stm32::PublicationReply,String>{Err("This transport does not support native controller publication overrides.".into())}
    fn output_activity(&self)->bool{false}
    fn request(&self, request: Value) -> Value;
    fn cached_state(&self) -> Value { empty_state() }
    fn try_cached_state(&self) -> Option<Value> { None }
    fn configuration_claims(&self) -> Vec<crate::module_configuration_routes::WriterPin> { vec![] }
    fn prepare_can_configuration(&self, _module: &str, _requester: &str, _reset: bool) -> Result<crate::stm32::CanConfigurationApproval, String> {
        Err("This gateway does not support native CAN configuration approval.".into())
    }
    fn apply_can_configuration(&self, _plan: &crate::stm32::CanConfigurationApproval, _admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>) -> Result<Value, String> {
        Err("This gateway does not support native CAN configuration approval.".into())
    }
    fn prepare_module_forget(&self, _module: &str) -> Result<Value, String> {
        Err("This gateway does not support protected module removal.".into())
    }
    fn apply_module_forget(&self, _module: &str, _hash: &str, _admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>) -> Result<Value, String> {
        Err("This gateway does not support protected module removal.".into())
    }
    fn prepare_controller_lifecycle(&self, _action: &str, _module: Option<&str>) -> Result<Value, String> {
        Err("This gateway does not support the requested controller layout action.".into())
    }
    fn standalone_action_read(&self, _module: &str, _expected: Option<(&str, u64)>) -> Result<Value, String> {
        Err("This gateway does not support standalone action discovery.".into())
    }
    fn standalone_action_invoke(&self, _module: &str, _invocation: &crate::actions::StandaloneInvocation, _admit: crate::actions::StandaloneAdmission) -> Result<Value, String> {
        Err("This gateway does not support protected standalone actions.".into())
    }
    fn apply_controller_lifecycle(&self, _action: &str, _module: Option<&str>, _hash: &str, _admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>) -> Result<Value, String> {
        Err("This gateway does not support the requested controller layout action.".into())
    }
    fn shutdown(&self);
}
impl Adapter for PicoService {
    fn standalone_action_invoke(&self, module: &str, invocation: &crate::actions::StandaloneInvocation, admit: crate::actions::StandaloneAdmission) -> Result<Value, String> {
        PicoService::standalone_action_invoke(self, module, invocation, admit)
    }
    fn standalone_action_read(&self, module: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
        PicoService::standalone_action_read(self, module, expected)
    }
    fn prepare_controller_lifecycle(&self, action: &str, module: Option<&str>) -> Result<Value, String> {
        PicoService::prepare_controller_lifecycle(self, action, module)
    }
    fn apply_controller_lifecycle(&self, action: &str, module: Option<&str>, hash: &str, admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>) -> Result<Value, String> {
        PicoService::apply_controller_lifecycle(self, action, module, hash, admit)
    }
    fn watch_workspace(&self,wake:Arc<osg_streams::NativeWake>){self.watch_workspace(wake)}
    fn workspace_snapshot(&self)->(Arc<Value>,BTreeMap<String,String>){self.workspace_snapshot()}
    fn set_workspace_owned(&self,owned:bool){self.set_workspace_owned(owned)}
    fn renew_workspace_client(&self,client:&str,admission:Option<crate::stm32::workspace::RenewalAdmission>)->Result<Vec<String>,String>{self.renew_workspace_client(client,admission)}
    fn retire_debug_inputs(&self, client: &str, generation: u64) {
        self.retire_debug_inputs(client, generation);
    }
    fn output_activity(&self)->bool{self.output_activity()}
    fn configuration_claims(&self) -> Vec<crate::module_configuration_routes::WriterPin> { self.configuration_claims() }
    fn cached_state(&self) -> Value { self.cached_state() }
    fn try_cached_state(&self) -> Option<Value> { self.try_cached_state() }
    fn request(&self, request: Value) -> Value {
        self.request(request)
    }
    fn shutdown(&self) {
        self.shutdown();
    }
}
impl Adapter for Stm32Service {
    fn standalone_action_invoke(&self, module: &str, invocation: &crate::actions::StandaloneInvocation, admit: crate::actions::StandaloneAdmission) -> Result<Value, String> {
        Stm32Service::standalone_action_invoke(self, module, invocation, admit)
    }
    fn standalone_action_read(&self, module: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
        Stm32Service::standalone_action_read(self, module, expected)
    }
    fn prepare_controller_lifecycle(&self, action: &str, module: Option<&str>) -> Result<Value, String> {
        Stm32Service::prepare_controller_lifecycle(self, action, module)
    }
    fn apply_controller_lifecycle(&self, action: &str, module: Option<&str>, hash: &str, admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>) -> Result<Value, String> {
        Stm32Service::apply_controller_lifecycle(self, action, module, hash, admit)
    }
    fn prepare_module_forget(&self, module: &str) -> Result<Value, String> {
        Stm32Service::prepare_module_forget(self, module)
    }
    fn apply_module_forget(&self, module: &str, hash: &str, admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>) -> Result<Value, String> {
        Stm32Service::apply_module_forget(self, module, hash, admit)
    }
    fn prepare_can_configuration(&self, module: &str, requester: &str, reset: bool) -> Result<crate::stm32::CanConfigurationApproval, String> {
        self.prepare_configuration_approval(module, requester, reset)
    }
    fn apply_can_configuration(&self, plan: &crate::stm32::CanConfigurationApproval, admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>) -> Result<Value, String> {
        self.apply_configuration_approval(plan, admit)
    }
    fn watch_publication(&self, wake: &Arc<osg_streams::NativeWake>) {
        Stm32Service::watch_publication(self, wake);
    }
    fn publication_fence(&self) -> Option<crate::stm32::PublicationFence> {
        Stm32Service::publication_fence(self)
    }
    fn try_publication_fence(&self) -> Option<Option<crate::stm32::PublicationFence>> {
        Stm32Service::try_publication_fence(self)
    }
    fn watch_resource_inventory(&self, wake: &Arc<osg_streams::NativeWake>) {
        self.watch_resource_inventory(wake);
    }
    fn panel_capture(&self, module: &str) -> Result<Arc<crate::stm32_panel_capture::Capture>, String> {
        Stm32Service::panel_capture(self, module)
    }
    fn watch_workspace(&self,wake:Arc<osg_streams::NativeWake>){self.watch_workspace(wake)}
    fn workspace_snapshot(&self)->(Arc<Value>,BTreeMap<String,String>){self.workspace_snapshot()}
    fn set_workspace_owned(&self,owned:bool){self.set_workspace_owned(owned)}
    fn renew_workspace_client(&self,client:&str,admission:Option<crate::stm32::workspace::RenewalAdmission>)->Result<Vec<String>,String>{self.renew_workspace_client(client,admission)}
    fn publication(&self,request:crate::stm32::PublicationRequest)->Result<crate::stm32::PublicationReply,String>{self.publication(request)}
    fn output_activity(&self)->bool{self.output_activity()}
    fn configuration_claims(&self) -> Vec<crate::module_configuration_routes::WriterPin> { self.configuration_claims() }
    fn cached_state(&self) -> Value { self.cached_state() }
    fn try_cached_state(&self) -> Option<Value> { self.try_cached_state() }
    fn request(&self, request: Value) -> Value {
        self.request(request)
    }
    fn shutdown(&self) {
        self.shutdown();
    }
}
#[path = "gateways/serial_topology.rs"]
mod serial_topology;

trait Provider: Send + Sync {
    fn ports(&self) -> Result<Vec<PortInfo>, String>;
    fn complete_ports(&self) -> Result<Vec<PortInfo>, String> { self.ports() }
    fn adapter(&self, backend: &str) -> Arc<dyn Adapter>;
    fn adapter_with_topology(&self, backend: &str, _: &Arc<serial_topology::SerialTopology>) -> Arc<dyn Adapter> {
        self.adapter(backend)
    }
}
struct NativeProvider;
impl Provider for NativeProvider {
    fn complete_ports(&self) -> Result<Vec<PortInfo>, String> {
        NativeFactory::complete_ports()
    }
    fn ports(&self) -> Result<Vec<PortInfo>, String> {
        NativeFactory.ports()
    }
    fn adapter(&self, backend: &str) -> Arc<dyn Adapter> {
        match backend {
            "pico" => Arc::new(PicoService::new()),
            _ => Arc::new(Stm32Service::new()),
        }
    }
    fn adapter_with_topology(&self, backend: &str, topology: &Arc<serial_topology::SerialTopology>) -> Arc<dyn Adapter> {
        if backend == "stm32" {
            Arc::new(Stm32Service::with_topology(topology.recovery_source()))
        } else {
            self.adapter(backend)
        }
    }
}

pub(crate) fn canonical_id(backend: &str, serial: &str) -> Option<String> {
    match backend {
        "pico"
            if serial
                .strip_prefix("OSG-PICO-")
                .is_some_and(|s| crate::protocol::identifier(s, 4, 64)) =>
        {
            Some(format!("pico:{serial}"))
        }
        "stm32"
            if serial.len() == 24
                && serial.bytes().all(|b| b.is_ascii_hexdigit())
                && serial.bytes().any(|b| b != b'0')
                && serial.bytes().any(|b| b != b'f' && b != b'F') =>
        {
            Some(format!("stm32:{}", serial.to_ascii_lowercase()))
        }
        _ => None,
    }
}
fn candidate(port: &PortInfo) -> Option<(&'static str, String)> {
    if !crate::transport::allowed_path(&port.path) {
        return None;
    }
    let serial = port.serial_number.as_deref()?;
    let hex = |s: &Option<String>, expected: &str| {
        s.as_deref()
            .is_some_and(|v| v.trim_start_matches("0x").eq_ignore_ascii_case(expected))
    };
    if hex(&port.vendor_id, "cafe") && hex(&port.product_id, "4010") {
        if let Some(id) = canonical_id("pico", serial) {
            return Some(("pico", id));
        }
    }
    if crate::stm32::candidate(port) {
        return canonical_id("stm32", serial).map(|id| ("stm32", id));
    }
    None
}
fn empty_state() -> Value {
    json!({"connected":false,"running":false,"needsReconnect":false,"reconnecting":false,"modules":[],"port":null,"ports":[]})
}
fn profile_guard_operation(command: &str) -> Option<&str> {
    if command.starts_with("controller_hid_") || command.starts_with("controller_vjoy_debug_") { return None; }
    if matches!(command, "profile_debug_controller_status" | "profile_debug_controller_input") {
        return None;
    }
    if command=="profile_companion_references" { return None; }
    if command=="profile_retired_recovery_status" { return None; }
    if command.starts_with("profile_retired_recovery_") { return Some("claim"); }
    if matches!(command,
        "companion_pairing_intent" | "companion_status" | "companion_inventory" | "companion_firmware_check" | "companion_usb_ports" | "companion_usb_status" | "companion_browser_certificate"
        | "companion_publish_begin" | "companion_publish_chunk" | "companion_publish_commit" | "companion_publish_abort" | "companion_prune"
        | "controller_list" | "controller_inspect" | "controller_reassign_preview" | "controller_forget_preview" | "controller_visibility_status" | "controller_visibility_inspect" | "controller_visibility_processes" | "controller_visibility_restore"
        | "integration_get_state" | "integration_catalogue" | "dcs_status" | "dcs_catalogue" | "game_get_state" | "game_metadata_get" | "game_telemetry_inspect" | "game_integration_settings_save" | "game_process_monitor_enable" | "game_process_monitor_cancel"
        | "game_tag_definitions_save" | "game_tags_save" | "game_discovery_start" | "game_background_save" | "game_add" | "game_save"|"game_rescan" | "game_remove" | "game_discovery_apply"
        | "module_usb_ports" | "module_usb_list" | "module_usb_status" | "module_usb_config_read" | "module_usb_actions_describe" | "module_usb_actions_state" | "module_usb_events_state" | "module_usb_events_read") { return None; }
    if command.starts_with("module_usb_") || command.starts_with("controller_") || command.starts_with("config_") || command.starts_with("action_") || matches!(command,"connect"|"disconnect"|"release"|"profile_reset") { return Some("claim"); }
    Some(command)
}
/// Only explicit writes/control changes interrupt a capture. Ordinary status,
/// catalogue and editor reads must not keep cancelling the native learner.
fn learning_interrupt(request:&Value)->bool{
    let command=request["command"].as_str().unwrap_or("");
    if command.starts_with("controller_hid_") || command.starts_with("controller_vjoy_debug_") { return false; }
    if command == "debug_invoke" && request["debugOperation"] == "keepalive" { return false; }
    if command.starts_with("profile_desktop_"){return !matches!(command,"profile_desktop_status"|"profile_desktop_preview"|"profile_desktop_audit_checkpoint"|"profile_desktop_audit_marker"|"profile_desktop_capture_application");}
    if command.starts_with("profile_"){return matches!(command,"profile_apply"|"profile_game_launch"|"profile_stop"|"profile_recover"|"profile_reset"|"profile_select"|"profile_selection_mode"|"profile_game_rule_save"|"profile_game_rule_remove"|"profile_game_preference_save"|"profile_game_preference_remove"|"profile_retired_recovery_recover"|"profile_retired_recovery_acknowledge"|"profile_retired_recovery_provision_recover"|"profile_retired_recovery_provision_cancel");}
    if command.starts_with("mapping_") || command=="companion_feedback_routes" { return false; }
    if command.starts_with("module_usb_")||command.starts_with("controller_")||command.starts_with("integration_")||command.starts_with("dcs_")||command.starts_with("game_")||command.starts_with("companion_"){
        return !matches!(command,
            "module_usb_ports"|"module_usb_list"|"module_usb_status"|"module_usb_config_read"|"module_usb_actions_describe"|"module_usb_actions_state"|"module_usb_events_state"|"module_usb_events_read"
            |"controller_list"|"controller_inspect"|"controller_reassign_preview"|"controller_forget_preview"|"controller_visibility_status"|"controller_visibility_inspect"|"controller_visibility_processes"
            |"integration_get_state"|"integration_catalogue"|"dcs_status"|"dcs_catalogue"|"game_get_state"|"game_metadata_get"|"game_telemetry_inspect"|"game_process_monitor_enable"|"game_process_monitor_cancel"|"game_discovery_start"|"game_background_save"|"companion_pairing_intent"|"companion_status"|"companion_inventory"|"companion_firmware_check"|"companion_usb_ports"|"companion_usb_status"|"companion_browser_certificate"
            |"companion_publish_begin"|"companion_publish_chunk"|"companion_publish_commit"|"companion_publish_abort"|"companion_prune");
    }
    matches!(command,"start"|"stop"|"apply"|"save"|"register"|"unregister"|"enable"|"disable"|"forget"|"update-profile"|"configure"|"claim"|"release"|"connect"|"disconnect"|"reconnect"|"remove"|"config_apply"|"config_apply_save"|"config_save"|"config_discard"|"config_reset"|"action_claim"|"action_claim_current"|"action_renew"|"action_release"|"action_invoke"|"action_invoke_owned"|"debug_invoke")
}
struct PendingProfileApply<'a>(&'a AtomicUsize);
impl Drop for PendingProfileApply<'_>{fn drop(&mut self){self.0.fetch_sub(1,Ordering::AcqRel);}}

type ProfileWake = osg_streams::NativeWake;
struct WakeProfileOnDrop<'a>(&'a ProfileWake);
impl Drop for WakeProfileOnDrop<'_> { fn drop(&mut self) { self.0.notify(); } }

#[derive(Clone)]
pub(crate) struct McpAuthorization {
    client: String,
    epoch: Option<u64>,
    deadline: Option<std::time::Instant>,
    storage_epoch: Option<String>,
    approved_game_remove: bool,
    approved_game_launch: bool,
    approved_discovery_apply: bool,
    approved_tag_removal: bool,
    approved_game_artwork_reset: bool,
}
pub(crate) fn valid_game_launch_hash(hash: &str) -> bool {
    hash.strip_prefix("sha256:").is_some_and(|digest| {
        digest.len() == 64 && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

impl McpAuthorization {
    pub(crate) fn client(&self) -> &str {
        &self.client
    }

    pub(crate) fn valid_until(mut self, deadline: std::time::Instant) -> Self {
        self.deadline = Some(deadline);
        self
    }
}
struct McpClientAuthorization {
    enabled: bool,
    epoch: u64,
    parent: Option<(String, u64)>,
}

impl McpClientAuthorization {
    fn permitted(&self, clients: &BTreeMap<String, Self>) -> bool {
        self.enabled && self.parent.as_ref().is_none_or(|(parent, epoch)| {
            clients.get(parent).is_some_and(|parent| {
                parent.enabled && parent.epoch == *epoch && parent.parent.is_none()
            })
        })
    }
}

/// One process can keep any number of independently addressed gateways connected.
/// The session map is held only while selecting an adapter, never during CDC I/O.
#[path="persistence/backup/gateway.rs"]
mod storage_controls;
mod game_observations;
#[path="gateways/workspace/mod.rs"]
mod workspace;
pub struct GatewayManager {
    workspace:workspace::Runtime,
    pub(crate) observations: crate::observations::Runtime,
    debug_inputs_observation: Option<osg_streams::Publisher>,
    pub(crate) can_input_observations: crate::stm32_panel_observations::Bridges,
    profile_read_models: crate::profile_read_models::Runtime,
    desktop_settings_observation: Option<crate::profile_desktop_settings::observation::Observation>,
    game_read_models: crate::game_read_models::Runtime,
    profile_samples: crate::profile_samples::Runtime,
    activity: crate::activity::Runtime,
    storage:crate::persistence::backup::Runtime,
    storage_commit: Arc<Mutex<()>>,
    widget_library: crate::widget_library::Runtime,
    profiles: Arc<Mutex<osg_profiles::service::Service>>,
    profile_resources: Arc<crate::profile_resources::Runtime>,
    profile_compilation: crate::profile_compilation::Runtime,
    profile_session: Arc<Mutex<crate::profile_session::Coordinator<crate::profile_session_host::NativeProfileHost>>>,
    debug_ingress: crate::profile_debug_controller::ingress::Ingress,
    profile_admission: Arc<RwLock<()>>,
    mcp_clients: Arc<Mutex<BTreeMap<String, McpClientAuthorization>>>,
    mcp_restore_server: Mutex<std::sync::Weak<crate::mcp::Server>>,
    profile_prepare: ProfilePrepare,
    profile_native: bool,
    profile_admission_epoch: Arc<AtomicU64>,
    profile_activations: Arc<profile_activation_progress::Tracker>,
    profile_pending: AtomicUsize,
    profile_learning: Arc<crate::profile_input_learning::Runtime>,
    retired_output_until:Mutex<Option<std::time::Instant>>,
    profile_closed: Arc<AtomicBool>,
    profile_wake: Arc<ProfileWake>,
    profile_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    profile_automatic: automatic::Runtime,
    profile_automatic_worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    pub(crate) module_usb: Arc<crate::module_usb_fleet::Fleet>,
    provider: Arc<dyn Provider>,
    serial_topology: Arc<serial_topology::SerialTopology>,
    sessions: Arc<Mutex<BTreeMap<String, Arc<dyn Adapter>>>>,
    inventory: Mutex<Vec<Value>>,
    system_inventory: Arc<crate::system_inventory::Runtime>,
    pub(crate) designer_compiler: Arc<crate::designer_compiler::Compiler>,
    pub(crate) designer_editor: crate::designer_editor::EditorBridge,
    pub(crate) profile_editor: crate::profile_editor::EditorBridge,
    driver_installer: std::sync::OnceLock<driver_installer::DriverInstaller>,
    pub(crate) ui_preferences:crate::persistence::ui::Preferences,
    configuration_gate: Arc<Mutex<()>>,
    profile_panels: Arc<ProfilePanelIo>,
    closed: Arc<AtomicBool>,
    games: Arc<crate::games::GamesRuntime>,
    game_admission: RwLock<()>,
    pub(crate) controllers: Arc<osg_controller_input::ControllerService>,
    retired_recovery: Arc<crate::profile_retired_recovery::Recovery>,
    companion_host: Arc<crate::companion_host::Runtime>,
    #[cfg(test)]
    test_namespace: Option<tempfile::TempDir>,
}
impl Default for GatewayManager {
    fn default() -> Self {
        Self::new()
    }
}
impl GatewayManager {
    pub(crate) fn can_input_capture(&self, gateway: &str, module: &str) -> Result<Arc<crate::stm32_panel_capture::Capture>, String> {
        let state = self.profile_panels.can_snapshot(gateway)?;
        if !state["modules"].as_array().is_some_and(|modules| modules.iter().any(|entry| entry["id"] == module)) {
            return Err("Unknown CAN input module.".into());
        }
        self.profile_panels.can_capture(gateway, module)
    }
    fn configuration_claims(&self) -> Vec<(String, crate::module_configuration_routes::WriterPin)> {
        let sessions = self.sessions.lock().unwrap_or_else(|p|p.into_inner()).iter()
            .map(|(id,adapter)|(id.clone(),adapter.clone())).collect::<Vec<_>>();
        sessions.into_iter().flat_map(|(id,adapter)|adapter.configuration_claims().into_iter().map(move |pin|(id.clone(),pin))).collect()
    }
    fn cached_gateways(&self) -> Vec<(String, Value)> {
        let sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner()).iter()
            .map(|(id, adapter)| (id.clone(), adapter.clone())).collect::<Vec<_>>();
        sessions.into_iter().map(|(id, adapter)| (id, adapter.cached_state())).collect()
    }

    pub fn new() -> Self {
        Self::with_options(Arc::new(NativeProvider), true)
    }
    fn with_provider(provider: Arc<dyn Provider>) -> Self {
        Self::with_options(provider, false)
    }
    fn with_options(provider: Arc<dyn Provider>, native: bool) -> Self {
        #[cfg(test)]
        if !native {
            let directory=crate::test_directory();
            let mut manager=Self::with_options_at(provider,false,Some(directory.path().join("dcs.json")));
            manager.test_namespace=Some(directory);
            return manager;
        }
        Self::with_options_at(provider, native, None)
    }
    #[cfg(test)]
    pub(crate) fn mcp_test_manager() -> Self {
        struct NoDevices;
        impl Provider for NoDevices {
            fn ports(&self) -> Result<Vec<PortInfo>, String> { Ok(vec![]) }
            fn adapter(&self, _: &str) -> Arc<dyn Adapter> { panic!("MCP service tests must not acquire hardware") }
        }
        let directory = crate::test_directory().keep();
        Self::with_options_at(Arc::new(NoDevices), false, Some(directory.join("config.json")))
    }
    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_retired_output() -> (Self, Value) {
        let mut manager = Self::mcp_test_manager();
        let root = crate::test_directory().keep();
        let (recovery, reference) =
            crate::profile_retired_recovery::mcp_test_recovery_with_retired_output(root);
        manager.retired_recovery = Arc::new(recovery);
        (manager, serde_json::to_value(reference).unwrap())
    }
    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_backup(database: osg_persistence::Database, directory: std::path::PathBuf) -> Self {
        let mut manager = Self::mcp_test_manager();
        manager.storage = crate::persistence::backup::Runtime::fixture(database, directory);
        manager.storage.bind_observation(&manager.observations).unwrap();
        manager
    }
    fn with_options_at(provider: Arc<dyn Provider>, native: bool, game_anchor: Option<std::path::PathBuf>) -> Self {
        let controllers = Arc::new(osg_controller_input::ControllerService::new(
            native.then(|| crate::config_paths::config_path().with_file_name("controllers.json")),
            native,
        ));
        let root = native.then(|| crate::config_paths::config_path().with_file_name("mappings"));
        let retired_recovery = Arc::new(crate::profile_retired_recovery::Recovery::new(root.clone(), native));
        let companion_clock = controllers.clone();
        #[cfg(windows)]
        let profile_deadline_wait = native.then(osg_desktop_output::worker::DeadlineWait::new)
            .and_then(|wait| wait.map_err(|error| eprintln!("Profile native deadline wait unavailable: {error}")).ok());
        #[cfg(windows)]
        let profile_wake = Arc::new(profile_deadline_wait.as_ref()
            .map(|wait| ProfileWake::with_signal(wait.signal())).unwrap_or_default());
        #[cfg(not(windows))]
        let profile_wake = Arc::new(ProfileWake::default());
        let companion_wake = profile_wake.clone();
        let companion_provider = Arc::new(osg_mapping_host::companions::CompanionProvider::with_wake(
            Arc::new(move || companion_clock.monotonic_us()),
            Arc::new(move || companion_wake.notify()),
        ));
        let companion_host = Arc::new(crate::companion_host::Runtime::new(
            native.then(|| crate::config_paths::config_path().with_file_name("companions")),
            companion_provider.clone(),
        ));
        if native { companion_host.start_detection(); }
        let sessions: Arc<Mutex<BTreeMap<String, Arc<dyn Adapter>>>> =
            Arc::new(Mutex::new(BTreeMap::new()));
        let targets = sessions.clone();
        let panel = Arc::new(move |request: Value| {
            let adapter = targets
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(request["gatewayId"].as_str().unwrap_or(""))
                .cloned();
            adapter.map_or_else(
                || json!({"ok":false,"error":"Connect the bound gateway first."}),
                |adapter| adapter.request(request),
            )
        });
        let game_panel = retired_game_io::panel(panel, retired_recovery.clone(), controllers.clone(), companion_host.clone());
        let isolated = game_anchor.is_some();
        let anchor = game_anchor.unwrap_or_else(crate::config_paths::config_path);
        let ui_preferences=crate::persistence::ui::Preferences::new(&anchor);
        let mut game_paths = crate::games::Paths::in_directory(anchor.parent().unwrap_or_else(|| std::path::Path::new(".")));
        // An explicit game namespace shares the current SQL provider settings.
        if let Some(setup_anchor) = std::env::var_os("OSG_GAMES_CONFIG").filter(|_|!isolated) {
            let setup_anchor = std::path::PathBuf::from(setup_anchor);
            game_paths.provider_setup = setup_anchor.with_extension("integration-setup.json");
        }
        #[cfg(not(test))]
        let games = Arc::new(crate::games::GamesRuntime::new(game_panel, game_paths, Arc::new(crate::game_discovery::NativePlatform), ui_preferences.clone()));
        #[cfg(test)]
        let games = Arc::new(crate::games::GamesRuntime::test_runtime(game_panel, game_paths, Arc::new(crate::game_discovery::NativePlatform)));
        let resource_sessions = sessions.clone();
        let resource_requests = sessions.clone();
        let resource_ports = provider.clone();
        let serial_topology = Arc::new(serial_topology::SerialTopology::default());
        let usb_discovery = serial_topology.clone();
        let recovery = native.then(|| serial_topology.recovery_source());
        let module_usb = Arc::new(crate::module_usb_fleet::Fleet::with_recovery(
            Arc::new(move || usb_discovery.refresh(resource_ports.as_ref())), native, recovery,
        ));
        let configuration_gate = Arc::new(Mutex::new(()));
        let closed = Arc::new(AtomicBool::new(false));
        let profile_panels = Arc::new(ProfilePanelIo::new(sessions.clone(), module_usb.clone(), configuration_gate.clone(), Arc::new(AtomicBool::new(false))));
        let system_inventory = Arc::new(crate::system_inventory::Runtime::new(native));
        let host_inventory_wake = Arc::new(osg_streams::NativeWake::default());
        let (collect, project, collect_host, schedule) = crate::profile_resource_sources::collector(
            controllers.clone(), companion_provider, companion_host.clone(), games.clone(),
            Arc::new(move || resource_sessions.lock().unwrap_or_else(|p| p.into_inner()).iter().filter_map(|(id, adapter)| {
                let state = adapter.cached_state();
                if native && state["connected"] == true {
                    let backend = id.split_once(':')?.0;
                    let serial = state["gatewaySerial"].as_str()?;
                    if canonical_id(backend, serial).as_deref() != Some(id.as_str()) {
                        return None;
                    }
                }
                Some((id.clone(), state))
            }).collect()),
            Arc::new(move |request| {
                let adapter = resource_requests.lock().unwrap_or_else(|p| p.into_inner()).get(request["gatewayId"].as_str().unwrap_or("")).cloned();
                adapter.map_or_else(|| json!({"ok":false,"error":"The inventory gateway is disconnected."}), |adapter| adapter.request(request))
            }),
            module_usb.clone(), native,
        );
        let profile_resources = Arc::new(crate::profile_resources::Runtime::new_with_projection(native.then(|| crate::config_paths::config_path().with_file_name("profile-resources-v1")), collect, project, schedule, native));
        if native {
            serial_topology.watch_inventory(profile_resources.inventory_wake());
            companion_host.watch_resource_inventory(profile_resources.projection_wake());
            games.read_model_signal().watch_resources(profile_resources.projection_wake());
            games.read_model_signal().watch_vehicle_routing(&profile_wake);
            controllers.watch_resource_inventory(&host_inventory_wake)
                .expect("profile inventory owns the controller resource watch");
            let controller_system_inventory = system_inventory.clone();
            profile_resources.start_host_inventory(collect_host, host_inventory_wake, move || controller_system_inventory.changed())
                .expect("controller resource inventory worker");
        }
        let profile_admission_epoch = Arc::new(AtomicU64::new(0));
        let profile_activations=Arc::new(profile_activation_progress::Tracker::default());
        let progress_tracker=profile_activations.clone();
        let profile_learning=Arc::new(crate::profile_input_learning::Runtime::new(profile_resources.clone(),controllers.clone(),profile_admission_epoch.clone()));
        let profile_sample_signal = crate::profile_samples::Signal::default();
        let input_wake = profile_wake.clone();
        let debug_ingress = crate::profile_debug_controller::ingress::Ingress::default();
        let profile_session = Arc::new(Mutex::new(crate::profile_session::Coordinator::new(
            crate::profile_session_host::NativeProfileHost::new(profile_resources.clone(), controllers.clone(), games.clone(), companion_host.clone(), profile_panels.clone(), native, profile_admission_epoch.clone())
                .with_progress(Arc::new(move|epoch,step,message|progress_tracker.note(epoch,step,message)))
                .with_input_wake(Arc::new(move || input_wake.notify()))
                .with_debug_ingress(debug_ingress.clone())
                .with_native_wake(profile_wake.clone())
                .with_sample_signal(profile_sample_signal.clone()),
            native.then(|| crate::config_paths::config_path().with_file_name("profile-session-v1.json")),
        )));
        let prepare_resources = profile_resources.clone();
        let prepare_games = games.clone();
        let prepare_companions = companion_host.clone();
        let prepare_controllers = controllers.clone();
        let prepare_session = profile_session.clone();
        let prepare_wake = profile_wake.clone();
        let profile_prepare: ProfilePrepare = Arc::new(move |candidate| {
            let outgoing = prepare_session.lock().unwrap_or_else(|p| p.into_inner()).native_handoff_source(candidate)?;
            let wake = prepare_wake.clone();
            crate::profile_session_host::NativeProfileHost::stage_with_output_handoff(&prepare_resources, &prepare_games, &prepare_companions, prepare_controllers.clone(), native, candidate, outgoing, Arc::new(move || wake.notify()))
        });
        let profile_closed = Arc::new(AtomicBool::new(false));
        let activity = crate::activity::Runtime::new(&anchor);
        let activity_devices = activity.metadata_wake(crate::activity::metadata::Group::Devices);
        system_inventory.watch_activity(&activity_devices);
        serial_topology.watch_activity(&activity_devices);
        games.read_model_signal().watch_activity(&activity.metadata_wake(crate::activity::metadata::Group::Games));
        companion_host.watch_activity(&activity.metadata_wake(crate::activity::metadata::Group::Companions));
        let activity_session = activity.session_observer();
        activity_session.lock().unwrap_or_else(|p|p.into_inner()).observe(profile_session.lock().unwrap_or_else(|p|p.into_inner()).status());
        let profile_worker = native.then(|| {
            let runtime = profile_session.clone();
            let closed = profile_closed.clone();
            let wake = profile_wake.clone();
            let activity_session = activity_session.clone();
            let worker = std::thread::spawn(move || {
                #[cfg(windows)]
                let mut deadline_wait = profile_deadline_wait;
                #[cfg(windows)]
                let mut foreground_watch = crate::profile_session_desktop::start_foreground_observer(wake.clone());
                while !closed.load(Ordering::Acquire) {
                    let observed = wake.observed();
                    #[cfg(windows)]
                    if foreground_watch.as_ref().is_some_and(|watch| watch.terminal()) {
                        drop(foreground_watch.take());
                        foreground_watch = crate::profile_session_desktop::start_foreground_observer(wake.clone());
                    }
                    let (service, deadline) = {
                        let mut runtime = runtime.lock().unwrap_or_else(|p| p.into_inner());
                        let _ = runtime.poll();
                        activity_session.lock().unwrap_or_else(|p|p.into_inner()).observe(runtime.status());
                        (runtime.service_interval(), runtime.next_deadline())
                    };
                    let timeout = crate::profile_session::scheduling::service_wait(service, deadline, std::time::Instant::now());
                    #[cfg(windows)]
                    if let Some(wait) = deadline_wait.as_mut() {
                        let current = wake.observed();
                        if current == observed && current != u64::MAX {
                            if let Err(error) = wait.wait(timeout) {
                                eprintln!("Profile native deadline wait failed: {error}");
                                deadline_wait = None;
                            }
                        }
                        continue;
                    }
                    wake.wait_scheduled(observed, timeout);
                }
            });
            let _ = profile_wake.bind_thread(worker.thread().clone());
            worker
        });
        let observations = crate::observations::Runtime::new();
        let debug_inputs_observation = observations.broker().register(osg_streams::TopicSpec {
            topic: "profiles.debug-inputs".into(), source: "profile-debug-inputs".into(),
            audiences: vec!["ui".into(), "browser".into(), "mcp".into()],
        }, json!({}), observations.captured_us(), "profile-debug-inputs".into()).ok();
        if let Err(error) = retired_recovery.observe(&observations) {
            eprintln!("Retained recovery observation unavailable: {error}");
        }
        if let Err(error) = profile_learning.observe(&observations) {
            eprintln!("Cannot start input learning observations: {error}");
        }
        let usb_system_inventory = system_inventory.clone();
        if let Err(error) = module_usb.observe_inventory(&observations, native.then(|| profile_resources.projection_wake()), move || usb_system_inventory.changed()) {
            eprintln!("Cannot start USB inventory observations: {error}");
        }
        if native {
            if let Err(error) = companion_host.hydrate_retained_metadata() {
                eprintln!("Retained companion metadata unavailable: {error}");
            }
        }
        if let Err(error) = companion_host.observe_presence(&observations) {
            eprintln!("Cannot start companion presence observations: {error}");
        }
        if let Err(error) = companion_host.observe_firmware(&observations) {
            eprintln!("Cannot start companion firmware observations: {error}");
        }
        if let Err(error) = companion_host.observe_listener(&observations) {
            eprintln!("Cannot start companion listener observations: {error}");
        }
        if let Err(error) = activity.observe_revision(&observations) {
            eprintln!("Cannot start activity observations: {error}");
        }
        if let Err(error) = profile_resources.observe_catalogue(&observations.broker()) {
            eprintln!("Cannot start profile resource observations: {error}");
        }
        if let Err(error) = profile_activations.observe(&observations.broker(), companion_host.clone(), profile_admission_epoch.clone()) {
            eprintln!("Cannot start profile activation observations: {error}");
        }
        if let Err(error) = system_inventory.observe(&observations) {
            eprintln!("Cannot start supplemental inventory observations: {error}");
        }
        let visibility_inventory = system_inventory.clone();
        controllers.watch_visibility_changes(Arc::new(move || visibility_inventory.changed()));
        let profile_inventory = system_inventory.clone();
        let profile_read_models = crate::profile_read_models::Runtime::new(observations.clone())
            .with_inventory_change(Arc::new(move || profile_inventory.changed()));
        let game_read_models=crate::game_read_models::Runtime::new(observations.clone(),games.clone());
        let desktop_settings_observation = crate::profile_desktop_settings::observation::Observation::register(&observations, native)
            .map_err(|error| eprintln!("Cannot start desktop settings observation: {error}")).ok();
        observations.watch_reader_lifecycle(games.read_model_signal().wake.clone());
        let sample_session = Arc::downgrade(&profile_session);
        let sample_capture = Arc::new(move |plans: &[Arc<crate::profile_session::inspection::samples::NodePlan>]| {
            plans.iter().map(|plan| {
                let session = sample_session.upgrade().ok_or("The applied sample coordinator stopped.")?;
                // Release between nodes; no encoder or subscriber work holds this guard.
                let result = session.lock().unwrap_or_else(|error| error.into_inner()).capture_samples(plan);
                result
            }).collect()
        });
        let profile_samples = crate::profile_samples::Runtime::new(observations.broker(), profile_sample_signal,
            sample_capture, format!("profile-samples:{}", controllers.capture_clock().id()));
        observations.watch_reader_lifecycle(profile_samples.reader_wake());
        let manager = Self {
            workspace:workspace::Runtime::new(),
            observations,
            debug_inputs_observation,
            can_input_observations: Default::default(),
            profile_read_models,
            desktop_settings_observation,
            game_read_models,
            profile_samples,
            activity,
            #[cfg(test)]
            test_namespace:None,
            module_usb,
            profile_resources,
            profile_compilation: crate::profile_compilation::Runtime::default(),
            profile_session,
            debug_ingress,
            profile_admission: Arc::new(RwLock::new(())),
            mcp_clients: Arc::new(Mutex::new(BTreeMap::new())),
            mcp_restore_server: Mutex::new(std::sync::Weak::new()),
            widget_library: crate::widget_library::Runtime::new(native.then(||crate::config_paths::config_path().with_file_name("widgets.json"))),
            profile_prepare,
            profile_native: native,
            profile_admission_epoch,
            profile_activations,
            profile_pending:AtomicUsize::new(0),
            retired_output_until:Mutex::new(None),
            profile_learning,
            profile_closed,
            profile_wake,
            profile_worker: Mutex::new(profile_worker),
            profile_automatic: automatic::Runtime::new(native.then(||crate::config_paths::config_path().with_file_name("profiles-activation-v1.json"))),
            profile_automatic_worker: Mutex::new(None),
            storage:crate::persistence::backup::Runtime::new(native),
            storage_commit: Arc::new(Mutex::new(())),
            profiles: Arc::new(Mutex::new(osg_profiles::service::Service::new(native.then(|| {
                crate::config_paths::config_path().with_file_name("profiles-v2")
            })))),
            provider,
            serial_topology,
            sessions,
            inventory: Mutex::new(Vec::new()),
            system_inventory,
            designer_compiler: Arc::default(),
            designer_editor: Default::default(),
            profile_editor: Default::default(),
            driver_installer: std::sync::OnceLock::new(),
            ui_preferences,
            configuration_gate,
            profile_panels,
            closed,
            games,
            game_admission: RwLock::new(()),
            controllers,
            retired_recovery,
            companion_host,
        };
        manager.restore_automatic_selection();
        // Recover a durable saved-panel head whose previous process stopped
        // before updating profile references. This is owner bootstrap, never
        // reader-triggered inventory or periodic reconciliation.
        if let Err(error) = manager.refresh_saved_panel_references() {
            eprintln!("Saved panel reference bootstrap failed: {error}");
        }
        manager.profile_session.lock().unwrap_or_else(|p| p.into_inner())
            .observe_desktop(manager.profile_read_models.desktop_observer());
        let library_observer = manager.profile_read_models.library_observer();
        let wake = manager.profile_automatic.wake.clone();
        let activity_profiles = manager.activity.metadata_wake(crate::activity::metadata::Group::Profiles);
        manager.profiles.lock().unwrap_or_else(|p| p.into_inner()).observe_read_model(Arc::new(move |snapshot| {
            library_observer(snapshot);
            wake.notify();
            activity_profiles.notify();
        }));
        let native_observer = manager.profile_read_models.native_observer();
        let wake = manager.profile_automatic.wake.clone();
        let game_changes = manager.games.read_model_signal();
        manager.profile_session.lock().unwrap_or_else(|p| p.into_inner()).observe_status(Arc::new(move |snapshot| {
            native_observer(snapshot);
            wake.notify();
            game_changes.wake_launch();
        }));
        manager.profile_automatic.observe_read_model(manager.profile_read_models.automatic_observer());
        if let Err(error) = manager.profile_read_models.start() {
            eprintln!("Profile observation topics unavailable: {error}");
        }
        if let Err(error)=manager.game_read_models.start(){eprintln!("Game observation topics unavailable: {error}");}
        manager.ui_preferences.bind_observations(&manager.observations);
        if let Err(error) = manager.storage.bind_observation(&manager.observations) {
            eprintln!("Backup observation unavailable: {error}");
        }
        if native {
            if let Err(error) = manager.widget_library.bind_observation(&manager.observations) {
                eprintln!("Designer workspace observation unavailable: {error}");
            }
        }
        if native { manager.start_activity(); }
        manager
    }
    fn decorate_profile_session(&self, response: &mut Value) {
        let status = serde_json::to_value(self.profile_session.lock().unwrap_or_else(|p| p.into_inner()).status()).unwrap();
        if let Some(session) = response.get_mut("session").and_then(Value::as_object_mut) {
            for key in ["state", "appliedSnapshot", "fault"] { session.insert(key.into(), status[key].clone()); }
        }
        response["profileSession"] = status;
        response["automatic"] = self.profile_automatic.view();
    }
    fn profile_session_request(&self, request: &Value, native_arrival_epoch: Option<u64>, native_authorization: Option<&McpAuthorization>) -> Result<Value, String> {
        let command = request["command"].as_str().ok_or("Choose a profile session operation.")?;
        let fields: &[&str] = match command {
            "profile_apply" => &["id", "expectedRevision", "gameId", "expectedActiveOwner", "activationId"],
            "profile_game_launch" => &["gameId", "expectedActiveOwner", "profileId", "rememberChoice", "expectedCandidatesHash"],
            "profile_stop" | "profile_recover" => &["activationId"],
            _ => return Err("Unknown profile session operation.".into()),
        };
        if request.as_object().ok_or("A profile session request must be an object.")?.keys().any(|key| key != "command" && !fields.contains(&key.as_str())) {
            return Err("Unknown field in profile session request.".into());
        }
        let expected_owner = request.get("expectedActiveOwner")
            .map(|value| serde_json::from_value::<Option<crate::profile_session::RunOwner>>(value.clone())
                .map_err(|_| "Activation requires the exact observed active owner or null.".to_owned()))
            .transpose()?;
        let staged_epoch = || native_arrival_epoch.filter(|epoch| self.profile_admission_epoch.load(Ordering::Acquire) == *epoch).ok_or("This staged profile request was cancelled by a newer native control. Submit it again explicitly.");
        match command {
            "profile_game_launch" => {
                let game_id = request["gameId"].as_str().filter(|id| osg_profiles::activation::valid_game_id(id)).ok_or("Choose a registered native game installation to launch.")?;
                return self.launch_profile_game(game_id, request, staged_epoch()?, expected_owner.as_ref(), native_authorization);
            },
            "profile_apply" => {
                let admission_epoch = staged_epoch()?;
                self.refresh_saved_panel_references()?;
                let id = request["id"].as_str().ok_or("Choose a saved profile to activate.")?;
                let expected = request["expectedRevision"].as_u64().filter(|revision| *revision > 0 && *revision <= osg_profiles::MAX_REVISION).ok_or("Activation requires the current saved profile version.")?;
                let (document, assignments, read_only, virtual_slots) = self.profiles.lock().unwrap_or_else(|p| p.into_inner()).compile_virtual_source(id)?;
                if document.revision != expected { return Err("The saved profile changed. Reload it before activating.".into()); }
                self.capture_profile_activation(request, &document, &assignments);
                let game_id = request.get("gameId").map(|value| value.as_str().filter(|id| osg_profiles::activation::valid_game_id(id)).map(str::to_owned).ok_or("Choose a registered game context or omit gameId for ordinary hardware.")).transpose()?;
                if let Some(game) = game_id.as_deref() { self.games.registered_profile_game(game)?; }
                if game_id.as_ref().is_some_and(|game| !document.eligibility.game_ids.is_empty() && !document.eligibility.game_ids.contains(game)) { return Err("This profile is not eligible for the selected game context.".into()); }
                self.pin_staged_manual(id,admission_epoch,expected_owner.as_ref(),native_authorization)?;
                crate::profile_session::apply_staged_admitted_checked(
                    &self.profile_session,
                    crate::profile_session::Candidate { virtual_slots, launch_preparation: false, document, assignments, read_only, game_id, admission_epoch: Some(admission_epoch), stage: None },
                    |candidate| self.prepare_profile_at(candidate,admission_epoch),
                    |candidate| {
                        let admission = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
                        let game_admission = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
                        self.check_mcp_authorization(native_authorization)?;
                        if self.closed.load(Ordering::Acquire)
                            || self.profile_admission_epoch.load(Ordering::Acquire) != admission_epoch {
                            return Err("Profile activation was cancelled by deactivation, recovery or a newer activation. Activate again explicitly.".into());
                        }
                        self.guard_retired_recovery()?;
                        let mut profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
                        let (document, assignments, read_only, virtual_slots) = profiles.compile_virtual_source(id)?;
                        let saved = crate::profile_session::Candidate { virtual_slots, launch_preparation: false,
                            document, assignments, read_only, game_id: candidate.game_id.clone(), admission_epoch: candidate.admission_epoch, stage: None,
                        };
                        candidate.stage.as_ref().ok_or("Fresh native preparation is missing.")?.validate(&saved)?;
                        if let Some(activation)=request["activationId"].as_str(){self.profile_activations.activating(activation);}
                        profiles.request(&json!({"command":"profile_select","id":id,"selectionSource":"manual"}))?;
                        Ok((admission, game_admission))
                    },
                    |coordinator| self.commit_profile_apply(coordinator, admission_epoch),
                    expected_owner.as_ref(),
                )?;
            },
            "profile_stop" => {
                let stopped={let mut session=self.profile_session.lock().unwrap_or_else(|p|p.into_inner());
                    if let Some(id)=request["activationId"].as_str(){self.identify_profile_cleanup(id,session.cleanup_profile_id());}
                    session.stop_with_progress(native_arrival_epoch.unwrap_or_else(||self.profile_admission_epoch.load(Ordering::Acquire)))};
                let pinned=self.automatic_stop_pin();stopped.and(pinned)?;
            },
            "profile_recover" => {
                let result={let mut session=self.profile_session.lock().unwrap_or_else(|p|p.into_inner());
                    if let Some(id)=request["activationId"].as_str(){self.identify_profile_cleanup(id,session.cleanup_profile_id());}
                    session.recover_with_progress(native_arrival_epoch.unwrap_or_else(||self.profile_admission_epoch.load(Ordering::Acquire)))};
                self.profile_automatic.retry_event();result?;
            },
            _ => unreachable!(),
        }
        let mut response = self.profiles.lock().unwrap_or_else(|p| p.into_inner()).request(&json!({"command":"profile_status"}))?;
        self.decorate_profile_session(&mut response);
        Ok(response)
    }
    fn pin_staged_manual(&self,id:&str,arrival_epoch:u64,expected_owner:Option<&Option<crate::profile_session::RunOwner>>,native_authorization:Option<&McpAuthorization>)->Result<(),String>{
        let _admission=self.profile_admission.write().unwrap_or_else(|p|p.into_inner());
        self.check_mcp_authorization(native_authorization)?;
        if self.closed.load(Ordering::Acquire)||self.profile_admission_epoch.load(Ordering::Acquire)!=arrival_epoch{return Err("Profile activation was cancelled by a newer native control.".into());}
        if let Some(expected)=expected_owner{self.profile_session.lock().unwrap_or_else(|p|p.into_inner()).check_expected_owner(expected)?;}
        self.automatic_manual_pin(id)?;
        self.profiles.lock().unwrap_or_else(|p|p.into_inner()).request(&json!({"command":"profile_selection_mode","mode":"manual"}))?;
        Ok(())
    }
    fn guard_retired_recovery(&self)->Result<(),String>{
        self.guard_driver_install_idle()?;
        self.guard_output_recovery_clear()
    }
    fn guard_output_recovery_clear(&self)->Result<(),String>{
        self.retired_recovery.guard_clear()?;
        self.games.guard_profile_takeover()
    }
    fn retired_recovery_request(&self,request:&Value)->Result<Value,String>{
        if request["command"]!="profile_retired_recovery_status"{
            self.profile_session.lock().unwrap_or_else(|p|p.into_inner()).guard_request("claim")?;
        }
        self.retired_recovery.request(request)
    }
    fn prepare_profile_at(&self,candidate:&crate::profile_session::Candidate,arrival_epoch:u64)->Result<Arc<crate::profile_session::Stage>,String>{
        let current=||self.profile_admission_epoch.load(Ordering::Acquire)==arrival_epoch;
        if !current(){return Err("Profile preparation was cancelled by a newer native control.".into());}
        self.note_profile_activation(arrival_epoch,"validating","Checking profile resources, mappings and device capabilities");
        self.guard_retired_recovery()?;
        let prepared=(self.profile_prepare)(candidate);
        if !current(){return Err("Profile preparation was cancelled by a newer native control.".into());}
        self.guard_retired_recovery()?;
        prepared
    }
    fn discover(&self) -> Result<Vec<Value>, String> {
        let mut ports = BTreeMap::<String, Value>::new();
        for port in self.serial_topology.refresh(self.provider.as_ref())? {
            let Some((backend, id)) = candidate(&port) else {
                continue;
            };
            let mut value = port.value();
            value["backend"] = json!(backend);
            value["gatewayId"] = json!(id);
            // macOS call-in/call-out aliases refer to the same interface.
            let path = port
                .path
                .replace("/dev/tty.usbmodem", "/dev/usbmodem")
                .replace("/dev/cu.usbmodem", "/dev/usbmodem");
            if !ports.contains_key(&path) || port.path.starts_with("/dev/cu.") {
                ports.insert(path, value);
            }
        }
        let ports: Vec<_> = ports.into_values().collect();
        if ports.len()>workspace::MAX_GATEWAYS{return Err("Workspace port limit exceeded.".into());}
        let mut inventory=self.inventory.lock().unwrap_or_else(|p|p.into_inner());
        let changed=*inventory!=ports;
        *inventory=ports.clone();drop(inventory);
        if changed{self.workspace.changed();}
        Ok(ports)
    }
    fn decorate(&self, mut response: Value, id: Option<&str>) -> Value {
        if !response["state"].is_object() {
            response["state"] = empty_state();
        }
        response["state"]["ports"] = json!(self
            .inventory
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone());
        if let Some(id) = id {
            response["state"]["gatewayId"] = json!(id);
            response["state"]["backend"] = json!(id.split_once(':').unwrap().0);
        }
        response
    }
    fn error(&self, message: &str, id: Option<&str>) -> Value {
        self.decorate(json!({"ok":false,"error":message}), id)
    }
    fn advance_profile_admission(&self) -> u64 {
        let epoch = self.profile_admission_epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        self.games.read_model_signal().wake_profile_admission();
        epoch
    }

    fn commit_profile_apply(&self, coordinator: &mut crate::profile_session::Coordinator<crate::profile_session_host::NativeProfileHost>, epoch: u64) {
        if coordinator.commit_command_epoch(epoch) {
            self.games.read_model_signal().wake_profile_admission();
        }
    }

    fn invalidate_learning(&self)->u64{let epoch=self.advance_profile_admission();self.profile_activations.admission_changed();self.profile_learning.invalidate("A native control/output request cancelled input learning. Restart explicitly when outputs are idle.");epoch}
    fn guard_learning(&self)->Result<(),String>{
        self.guard_driver_install_idle()?;
        self.guard_learning_resources()
    }
    fn guard_learning_resources(&self)->Result<(),String>{
        if self.profile_pending.load(Ordering::Acquire)!=0||self.profile_automatic.pending(){return Err("Wait for pending profile activation or mode changes to finish before input learning.".into());}
        self.profile_session.lock().unwrap_or_else(|p|p.into_inner()).guard_request("claim")?;
        self.guard_output_recovery_clear()?;
        let adapters=self.sessions.lock().unwrap_or_else(|p|p.into_inner()).values().cloned().collect::<Vec<_>>();
        let retired=self.retired_output_until.lock().unwrap_or_else(|p|p.into_inner()).is_some_and(|until|until>std::time::Instant::now());
        if retired||adapters.iter().any(|adapter|adapter.output_activity())||self.module_usb.output_activity(){return Err("Wait for independent device output leases and uncertain fallback recovery to finish before input learning.".into());}
        let visibility=self.controllers.request(&json!({"command":"controller_visibility_status"}))?;
        if self.controllers.visibility_active()||visibility["visibility"]["recovery"]["required"]!=false{return Err("Restore active/pending device visibility and its recovery before input learning.".into());}
        if !self.configuration_claims().is_empty()||!self.module_usb.configuration_claims().is_empty(){return Err("Release independent device configuration ownership before input learning.".into());}
        Ok(())
    }
    fn learning_request(&self,request:&Value, authorization: Option<&McpAuthorization>)->Result<Value,String>{
        let command=request["command"].as_str().ok_or("Choose an input-learning operation.")?;
        let fields:&[&str]=match command{"profile_input_learn_start"=>&["resourceId","generation","capabilityRevision"],"profile_input_learn_status"|"profile_input_learn_cancel"=>&["learnId"],_=>return Err("Unknown input-learning operation.".into())};
        if request.as_object().ok_or("Input learning requires an object.")?.keys().any(|key|key!="command"&&key!="clientId"&&!fields.contains(&key.as_str())){return Err("Unknown field in input-learning request.".into());}
        let text=|key:&str|request[key].as_str().ok_or_else(||format!("Input learning requires {key}."));
        match command{
            "profile_input_learn_start"=>{
                let epoch = {
                    let _admission = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
                    self.check_mcp_authorization(authorization)?;
                    if self.closed.load(Ordering::Acquire) { return Err("Cockpit has closed.".into()); }
                    self.guard_learning()?;
                    self.profile_admission_epoch.load(Ordering::Acquire)
                };
                self.profile_learning.start_at_admitted(
                    text("resourceId")?, text("generation")?, text("capabilityRevision")?, epoch,
                    || self.mcp_authorization_guard(authorization),
                )
            },
            "profile_input_learn_status"=>self.profile_learning.status(text("learnId")?),
            _=>{
                let _authorized = self.mcp_authorization_guard(authorization)?;
                self.profile_learning.cancel(text("learnId")?)
            },
        }
    }
    fn guard_game_registration(&self, request: &Value) -> Result<(), String> {
        let command = request["command"].as_str().unwrap_or("");
        if matches!(command, "game_add" | "game_save"|"game_rescan" | "game_remove" | "game_discovery_apply" | "game_installation_select") {
            if self.profile_pending.load(Ordering::Acquire) != 0 {
                return Err("Wait for profile activation or launch to finish before changing game registrations.".into());
            }
            let session = self.profile_session.lock().unwrap_or_else(|poison| poison.into_inner());
            if let Some(active_game) = session.active_game_context() {
                if request["gameId"] == active_game || matches!(command,"game_add"|"game_discovery_apply") {
                    return Err("Deactivate the selected game profile before changing its registration or importing installations.".into());
                }
            }
        }
        Ok(())
    }
    #[cfg(test)]
    fn game_metadata_request(&self, request: &Value, native_authorization: Option<&McpAuthorization>) -> Value {
        self.game_metadata_request_at(request,native_authorization,native_authorization.is_some())
    }
    fn game_metadata_request_at(&self, request: &Value, native_authorization: Option<&McpAuthorization>, mcp_request: bool) -> Value {
        if self.closed.load(Ordering::Acquire) { return self.error("Cockpit gateway manager has closed.", None); }
        if !request.is_object() || request.to_string().len() > GAME_METADATA_REQUEST_LIMIT
            || !request["clientId"].as_str().is_some_and(|id| crate::protocol::identifier(id, 16, 80)) {
            return self.error("Invalid game metadata client or request.", None);
        }
        // Manifest enumeration, image decoding and catalogue discovery happen
        // before admission. Stop must not wait for a slow library or source file.
        if request["command"] == "game_remove"
            && native_authorization.is_some_and(|authorization| !authorization.approved_game_remove)
        {
            return self.error("MCP game removal requires an explicit approved request.", None);
        }
        if mcp_request && request["command"] == "game_background_save" && request.get("path") == Some(&Value::Null)
            && !native_authorization.is_some_and(|authorization| authorization.approved_game_artwork_reset) {
            return self.error("MCP game artwork reset requires an explicit approved request.", None);
        }
        let preparation=if mcp_request {
            self.games.prepare_metadata_for_mcp(request,native_authorization.is_some_and(|authorization|authorization.approved_discovery_apply),native_authorization.is_some_and(|authorization|authorization.approved_tag_removal),native_authorization.is_some_and(|authorization|authorization.approved_game_artwork_reset))
        }else{self.games.prepare_metadata(request)};
        let prepared: crate::games::PreparedMetadata = match preparation {
            Ok(prepared) => prepared,
            Err(error) => return self.error(&error, None),
        };
        let committed = {
            let _profile = self.profile_admission.read().unwrap_or_else(|poison| poison.into_inner());
            let _game = self.game_admission.write().unwrap_or_else(|poison| poison.into_inner());
            if self.closed.load(Ordering::Acquire) {
                Err("Cockpit gateway manager has closed.".into())
            } else {
                self.check_mcp_authorization(native_authorization)
                    .and_then(|()| {
                        if mcp_request && prepared.destructive_discovery_count>0
                            && !native_authorization.is_some_and(|authorization| authorization.approved_discovery_apply) {
                            Err("MCP destructive discovery changes require an explicit approved request.".into())
                        } else if mcp_request && prepared.removed_tag_count>0
                            && !native_authorization.is_some_and(|authorization| authorization.approved_tag_removal) {
                            Err("MCP tag removal requires an explicit approved request.".into())
                        } else {Ok(())}
                    })
                    .and_then(|()| self.guard_game_registration(request)).and_then(|()| {
                    if learning_interrupt(request) { self.invalidate_learning(); }
                    self.games.commit_metadata(prepared)
                })
            }
        };
        // Collection and presentation reads are outside both admission guards.
        if committed.is_ok() {
            self.games.finish_metadata();
            if matches!(request["command"].as_str(), Some("game_add" | "game_save" | "game_rescan" | "game_remove" | "game_discovery_apply" | "game_installation_select")) {
                // Publish configured membership before acknowledging the change.
                let _ = self.profile_resources.refresh_native();
            }
            self.profile_wake.notify();
        }
        let mut response = match committed {
            Ok(()) => self.decorate(json!({"ok":true,"state":empty_state()}), None),
            Err(error) => self.error(&error, None),
        };
        response["state"]["games"] = self.games.status();
        response
    }
    pub fn request(&self, request: Value) -> Value {
        self.request_checked(request, None, false, None)
    }
    /// MCP inspection observes saved revisions without the UI's implicit
    /// companion-library reference refresh. Explicit writes retain native rules.
    pub(crate) fn mcp_request(&self, request: Value) -> Value {
        if request["command"] == "game_remove" {
            return self.error("MCP game removal requires an explicit approved request.", None);
        }
        if request["command"] == "profile_game_launch" {
            return self.error("MCP game launch requires an explicit approved request.", None);
        }
        self.request_checked(request, None, true, None)
    }
    /// Revocation is linearized against final native takeover. It fences only
    /// this client's pending work and never stops a previously committed run.
    pub(crate) fn mcp_authorize_client(&self, client: &str, authorized: bool) {
        let _admission = self.profile_admission.write().unwrap_or_else(|p|p.into_inner());
        self.set_mcp_authorization_admitted(client, authorized);
        if !authorized { self.controllers.release_hid_client(client); }
    }

    /// Register a fresh child under the exact current parent authority while
    /// final native admission excludes a concurrent parent revocation.
    pub(crate) fn mcp_authorize_assistant_child(&self, child: &str, parent: &str) -> Result<(), String> {
        if !child.starts_with(crate::mcp_tools::NATIVE_ASSISTANT_CLIENT_PREFIX)
            || parent.starts_with(crate::mcp_tools::NATIVE_ASSISTANT_CLIENT_PREFIX)
        {
            return Err("An assistant child requires an authenticated MCP parent.".into());
        }
        let _admission = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
        let mut clients = self.mcp_clients.lock().unwrap_or_else(|p| p.into_inner());
        if !self.mcp_runtime_open() {
            return Err("Cockpit is stopped for restore.".into());
        }
        let parent_epoch = clients.get(parent)
            .filter(|parent| parent.enabled && parent.parent.is_none())
            .map(|parent| parent.epoch)
            .ok_or("The requesting MCP client is no longer authorized.")?;
        if clients.contains_key(child) {
            return Err("This assistant child is already registered.".into());
        }
        clients.insert(child.into(), McpClientAuthorization {
            enabled: true,
            epoch: 1,
            parent: Some((parent.into(), parent_epoch)),
        });
        Ok(())
    }

    pub(crate) fn mcp_runtime_open(&self) -> bool {
        !self.closed.load(Ordering::Acquire)
    }

    fn stop_runtime_for_restore(&self) {
        // Serialize the restore boundary against short MCP mutations that
        // intentionally use the registry instead of profile admission.
        let _clients = self.mcp_clients.lock().unwrap_or_else(|p| p.into_inner());
        self.closed.store(true, Ordering::Release);
        self.profile_closed.store(true, Ordering::Release);
    }

    pub(crate) fn mcp_settings_admission(&self) -> Result<std::sync::RwLockReadGuard<'_, ()>, String> {
        let admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        if !self.mcp_runtime_open() {
            return Err("Cockpit is stopped for restore. Restart before changing MCP settings.".into());
        }
        Ok(admission)
    }

    pub(crate) fn bind_mcp_restore_server(&self, server: std::sync::Weak<crate::mcp::Server>) {
        *self.mcp_restore_server.lock().unwrap_or_else(|p| p.into_inner()) = server;
    }

    fn notify_mcp_restore_stop(&self) {
        let server = self.mcp_restore_server.lock().unwrap_or_else(|p| p.into_inner()).upgrade();
        if let Some(server) = server {
            server.runtime_stopped_for_restore();
        }
    }

    pub(crate) fn mcp_retire_assistant_client(&self, client: &str) {
        assert!(client.starts_with(crate::mcp_tools::NATIVE_ASSISTANT_CLIENT_PREFIX));
        let _admission = self.profile_admission.write().unwrap_or_else(|p|p.into_inner());
        self.set_mcp_authorization_admitted(client, false);
        self.mcp_clients.lock().unwrap_or_else(|p|p.into_inner()).remove(client);
        self.controllers.release_hid_client(client);
    }
    // The caller owns profile admission for this policy transition. Keeping the
    // registry update separate also permits deterministic queued-writer tests.
    fn set_mcp_authorization_admitted(&self, client: &str, authorized: bool) {
        let mut clients = self.mcp_clients.lock().unwrap_or_else(|p|p.into_inner());
        let retired = clients.get(client).filter(|current| !authorized && current.enabled)
            .map(|current| current.epoch);
        match clients.get_mut(client) {
            Some(current) if current.enabled != authorized => {
                if let Some(epoch) = current.epoch.checked_add(1) {
                    current.epoch = epoch;
                    current.enabled = authorized;
                } else {
                    current.enabled = false;
                }
            }
            Some(_) => {}
            None => { clients.insert(client.into(), McpClientAuthorization { enabled: authorized, epoch: 1, parent: None }); }
        }
        let mut children = Vec::new();
        if !authorized {
            for (id, current) in clients.iter_mut() {
                if current.parent.as_ref().is_some_and(|(parent, _)| parent == client) {
                    children.push((id.clone(), current.epoch));
                    current.enabled = false;
                    current.epoch = current.epoch.saturating_add(1);
                }
            }
        }
        drop(clients);
        if !authorized {
            if retired.is_some() || !children.is_empty() {
                let adapters = self.sessions.lock().unwrap_or_else(|p| p.into_inner())
                    .values().cloned().collect::<Vec<_>>();
                for adapter in adapters {
                    if let Some(generation) = retired {
                        adapter.retire_debug_inputs(client, generation);
                    }
                    for (child, generation) in &children {
                        adapter.retire_debug_inputs(child, *generation);
                    }
                }
            }
            self.companion_host.retire_pairing_intent(Some(client));
            self.designer_compiler.retire_owner(client);
            self.designer_editor.retire_owner(client);
            self.profile_editor.retire_owner(client);
            crate::xplane::permissions::cancel_approval_client(client);
            for (child, _) in children {
                self.controllers.release_hid_client(&child);
                self.designer_compiler.retire_owner(&child);
                self.designer_editor.retire_owner(&child);
                self.profile_editor.retire_owner(&child);
                self.companion_host.retire_pairing_intent(Some(&child));
                crate::xplane::permissions::cancel_approval_client(&child);
            }
        }
    }
    fn capture_mcp_authorization(&self, client: &str) -> Result<Option<McpAuthorization>, String> {
        let clients = self.mcp_clients.lock().unwrap_or_else(|p|p.into_inner());
        let current = clients.get(client);
        if current.is_some_and(|current| !current.permitted(&clients))
            || (current.is_none() && client.starts_with(crate::mcp_tools::NATIVE_ASSISTANT_CLIENT_PREFIX))
        {
            return Err("MCP authorization was revoked or disabled before native activation admission.".into());
        }
        Ok(current.map(|current|McpAuthorization { client: client.into(), epoch: Some(current.epoch), deadline: None, storage_epoch: None, approved_game_remove: false, approved_game_launch: false, approved_discovery_apply: false, approved_tag_removal: false, approved_game_artwork_reset: false }))
    }
    fn check_mcp_authorization(&self, captured: Option<&McpAuthorization>) -> Result<(), String> {
        Self::check_mcp_registry(&self.mcp_clients, captured)
    }
    fn check_mcp_registry(clients: &Mutex<BTreeMap<String, McpClientAuthorization>>, captured: Option<&McpAuthorization>) -> Result<(), String> {
        Self::lock_mcp_registry(clients, captured).map(drop)
    }

    fn mcp_authorization_guard(
        &self,
        captured: Option<&McpAuthorization>,
    ) -> Result<Option<std::sync::MutexGuard<'_, BTreeMap<String, McpClientAuthorization>>>, String> {
        let guard = Self::lock_mcp_registry(&self.mcp_clients, captured)?;
        if guard.is_some() && !self.mcp_runtime_open() {
            return Err("Cockpit is stopped for restore.".into());
        }
        Ok(guard)
    }

    pub(crate) fn take_designer_edit(&self, id: uuid::Uuid) -> Result<Option<crate::designer_editor::edit::EditTask>, String> {
        let Some(authorization) = self.designer_editor.edit_authorization(id) else { return Ok(None); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.designer_editor.take_edit(id))
    }

    pub(crate) fn take_profile_editor_mutation(&self, id: uuid::Uuid) -> Result<Option<crate::profile_editor::mutation::MutationTask>, String> {
        let Some(authorization) = self.profile_editor.mutation_authorization(id) else { return Ok(None); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.profile_editor.take_mutation(id))
    }

    pub(crate) fn commit_profile_editor_save(&self, id: uuid::Uuid) -> Result<Value, String> {
        let (authorization, mut request) = self.profile_editor.admit_save(id)?;
        let expected = serde_json::from_value::<Option<crate::profile_session::RunOwner>>(request["expectedActiveOwner"].clone())
            .map_err(|_| "Provide the exact observed active owner or null.")?;
        if request["command"] == "profile_draft_save" {
            request.as_object_mut().unwrap().remove("expectedActiveOwner");
        }
        request["clientId"] = json!(authorization.client());
        let response = self.request_checked(request, Some(expected), true, Some(authorization));
        if response["ok"] != true {
            return Err(response["error"].as_str().unwrap_or("Native Profiles save failed.").into());
        }
        let profiles = &response["state"]["profiles"];
        self.profile_editor.record_save(id, profiles)?;
        Ok(profiles.clone())
    }

    pub(crate) fn take_profile_editor_open(&self, id: uuid::Uuid) -> Result<Option<crate::profile_editor::open::OpenTask>, String> {
        let Some(authorization) = self.profile_editor.open_authorization(id) else { return Ok(None); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.profile_editor.take_open(id))
    }

    pub(crate) fn confirm_profile_editor_open(&self, id: uuid::Uuid, visible: Option<crate::profile_editor::open::ExpectedEditor>, protected: &[uuid::Uuid]) -> Result<Value, String> {
        let authorization = self.profile_editor.open_authorization(id).ok_or("The Profiles open request is unavailable.")?;
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        self.profile_editor.confirm_open(id, visible, protected, |source, new_draft| {
            let mut profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
            let listing = profiles.request(&json!({"command":"profile_list"}))?;
            let rows = listing["profiles"].as_array().ok_or("The saved profile library is unavailable.")?;
            let read_only = listing["readOnly"].as_bool().unwrap_or(true);
            if new_draft && (read_only || rows.len() >= osg_profiles::MAX_PROFILES) {
                return Err("The profile library is read-only or full.".into());
            }
            let mut prepared = json!({"profiles":rows,"readOnly":read_only});
            if let Some((profile, expected)) = source {
                let record = profiles.request(&json!({"command":"profile_assignments_get","id":profile}))?;
                if record["document"]["id"] != json!(profile) || record["document"]["revision"].as_u64() != Some(expected) {
                    return Err("The saved source profile revision changed. Read the profile again.".into());
                }
                prepared["document"] = record["document"].clone();
                prepared["assignments"] = record["assignments"].clone();
                prepared["readOnly"] = json!(read_only || record["readOnly"] == true);
                if new_draft && prepared["readOnly"] == true {
                    return Err("The source profile is read-only.".into());
                }
            }
            Ok(prepared)
        })
    }

    pub(crate) fn finish_profile_editor_open(&self, id: uuid::Uuid, snapshot: Option<crate::profile_editor::Snapshot>, error: Option<String>) -> Result<bool, String> {
        let Some(authorization) = self.profile_editor.open_authorization(id) else { return Ok(false); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.profile_editor.finish_open(id, snapshot, error))
    }

    pub(crate) fn take_designer_save(&self, id: uuid::Uuid) -> Result<Option<crate::designer_editor::save::SaveTask>, String> {
        let Some(authorization) = self.designer_editor.save_authorization(id) else { return Ok(None); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.designer_editor.take_save(id))
    }

    pub(crate) fn commit_designer_save_workspace(&self, id: uuid::Uuid, workspace: Value) -> Result<Value, String> {
        let authorization = self.designer_editor.save_authorization(id).ok_or("The mounted designer save is unavailable.")?;
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        self.designer_editor.commit_save(id, workspace, |request| self.widget_library.workspace_request(&request))
    }

    pub(crate) fn designer_save_companion(&self, id: uuid::Uuid, command: String, companion: Value) -> Result<Value, String> {
        let authorization = self.designer_editor.admit_save_companion(id, &command, &companion)?;
        let response = self.request_checked(json!({"command":command,"clientId":authorization.client,"companion":companion}),
            None, true, Some(authorization));
        self.designer_editor.record_save_companion(id, &command, &companion, &response)?;
        if response["ok"] == true {
            Ok(response["state"]["companions"].clone())
        } else {
            Err(response["error"].as_str().unwrap_or("The companion host rejected the publication.").into())
        }
    }

    fn designer_save(&self, command: &str, request: &Value, authorization: &McpAuthorization) -> Result<Value, String> {
        let current = || self.widget_library.with_workspace_revisions(|workspace, library| {
            request["expectedWorkspaceRevision"].as_u64() == Some(workspace)
                && request["expectedLibraryRevision"].as_u64() == Some(library)
        });
        if !current()? {
            return Err("Designer or widget library revision conflict. Reload before saving.".into());
        }
        let result = self.designer_editor.save_request(command, request, authorization.clone(),
            || self.mcp_authorization_guard(Some(authorization)))?;
        if command == "designer_editor_prepare_save" && !current()? {
            return Err("Designer or widget library changed during compilation. Prepare the save again.".into());
        }
        Ok(result)
    }

    pub(crate) fn mcp_designer_discard_preview(&self, session: &str, revision: u64, authorization: &McpAuthorization) -> Result<Option<&'static str>, String> {
        self.designer_editor.discard_preview(&authorization.client, session, revision,
            || self.mcp_authorization_guard(Some(authorization)))
    }

    pub(crate) fn mcp_profile_discard_preview(&self, session: &str, revision: u64, authorization: &McpAuthorization) -> Result<Option<&'static str>, String> {
        self.profile_editor.discard_preview(&authorization.client, session, revision,
            || self.mcp_authorization_guard(Some(authorization)))
    }

    pub(crate) fn mcp_approved_profile_discard(&self, session: &str, revision: u64, authorization: McpAuthorization) -> Value {
        use crate::profile_editor::mutation::Mutation;
        let request = json!({"sessionId":session,"expectedEditorRevision":revision});
        let authorize = || self.mcp_authorization_guard(Some(&authorization));
        match self.profile_editor.mutate(Mutation::Discard { allow_dirty: true }, &request, authorization.clone(), authorize) {
            Ok(data) => json!({"ok":true,"state":{"profileEditor":data}}),
            Err(error) => self.error(&error,None),
        }
    }

    pub(crate) fn mcp_approved_designer_discard(&self, session: &str, revision: u64, authorization: McpAuthorization) -> Value {
        let request = json!({"sessionId":session,"expectedEditorRevision":revision});
        match self.designer_discard(&request, &authorization, true) {
            Ok(data) => json!({"ok":true,"state":{"designerEditor":data}}),
            Err(error) => self.error(&error,None),
        }
    }

    fn designer_discard(&self, request: &Value, authorization: &McpAuthorization, approved_dirty: bool) -> Result<Value, String> {
        let (revision, library_revision) = self.widget_library.with_workspace_revisions(|workspace, library| (workspace, library))?;
        let mut data = self.designer_editor.discard_request(
            &authorization.client, request, authorization.clone(), approved_dirty,
            || self.mcp_authorization_guard(Some(authorization)),
        )?;
        data["revision"] = json!(revision);
        data["libraryRevision"] = json!(library_revision);
        Ok(data)
    }

    pub(crate) fn take_designer_open(&self, id: uuid::Uuid) -> Result<Option<crate::designer_editor::open::OpenTask>, String> {
        let Some(authorization) = self.designer_editor.open_authorization(id) else { return Ok(None); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.designer_editor.take_open(id))
    }

    pub(crate) fn confirm_designer_open(&self, id: uuid::Uuid, protected: &[uuid::Uuid]) -> Result<bool, String> {
        let Some(authorization) = self.designer_editor.open_authorization(id) else { return Ok(false); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        self.widget_library.with_workspace_revisions(|workspace, library| {
            self.designer_editor.confirm_open(id, protected, workspace, library)
        })?
    }

    pub(crate) fn finish_designer_open(&self, id: uuid::Uuid, snapshot: Option<crate::designer_editor::Snapshot>, error: Option<String>) -> Result<bool, String> {
        let Some(authorization) = self.designer_editor.open_authorization(id) else { return Ok(false); };
        let _authorized = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.designer_editor.finish_open(id, snapshot, error))
    }

    // Short, early mutations can use the registry without waiting for profile
    // admission. Drop this guard before acquiring profile or game admission.
    fn lock_mcp_registry<'a>(
        clients: &'a Mutex<BTreeMap<String, McpClientAuthorization>>,
        captured: Option<&McpAuthorization>,
    ) -> Result<Option<std::sync::MutexGuard<'a, BTreeMap<String, McpClientAuthorization>>>, String> {
        let Some(captured) = captured else { return Ok(None); };
        if captured.deadline.is_some_and(|deadline| std::time::Instant::now() >= deadline) {
            return Err("MCP approval expired before native admission.".into());
        }
        let clients = clients.lock().unwrap_or_else(|p|p.into_inner());
        match (captured.epoch, clients.get(&captured.client)) {
            (None, None) => Ok(Some(clients)),
            (Some(epoch), Some(current)) if current.permitted(&clients) && current.epoch == epoch => Ok(Some(clients)),
            _ => Err("MCP authorization was revoked or changed before native admission.".into()),
        }
    }
    /// Capture approval authority while native admission excludes revocation.
    /// An unregistered caller cannot obtain a protected-operation ticket.
    pub(crate) fn mcp_approval_authorization(&self, native_client: &str) -> Result<McpAuthorization, String> {
        let _admission = self.profile_admission.read().unwrap_or_else(|p|p.into_inner());
        self.capture_mcp_authorization(native_client)?
            .ok_or_else(|| "MCP approval requires an authorized registered client.".into())
    }
    /// Consume the authority captured when approval was requested, without
    /// upgrading it to the client's current authorization after a policy change.
    pub(crate) fn mcp_approved_profile_delete(&self, request: Value, expected_owner: Value, authorization: McpAuthorization) -> Value {
        if request["command"] != "profile_delete" || request["clientId"].as_str() != Some(authorization.client.as_str()) {
            return self.error("MCP approval does not authorize this command or client.", None);
        }
        let expected = match serde_json::from_value::<Option<crate::profile_session::RunOwner>>(expected_owner) {
            Ok(expected) => expected,
            Err(_) => return self.error("Provide the exact observed active owner or null.", None),
        };
        self.request_checked(request, Some(expected), true, Some(authorization))
    }
    /// Consume an explicit approval ticket for a game removal at the exact
    /// saved library revision observed when the proposal was prepared.
    pub(crate) fn mcp_approved_game_remove(&self, request: Value, mut authorization: McpAuthorization) -> Value {
        if request["command"] != "game_remove"
            || request["clientId"].as_str() != Some(authorization.client.as_str())
        {
            return self.error("MCP approval does not authorize this command or client.", None);
        }
        if request["expectedRevision"].as_u64().is_none() {
            return self.error("Provide the exact observed game library revision.", None);
        }
        authorization.approved_game_remove = true;
        self.request_checked(request, None, true, Some(authorization))
    }
    /// Consume explicit approval for a game launch bound to the exact choices
    /// snapshot and active profile owner shown when the proposal was prepared.
    pub(crate) fn mcp_approved_game_launch(&self, request: Value, mut authorization: McpAuthorization) -> Value {
        if request["command"] != "profile_game_launch"
            || request["clientId"].as_str() != Some(authorization.client.as_str())
        {
            return self.error("MCP approval does not authorize this command or client.", None);
        }
        if !request["expectedCandidatesHash"].as_str().is_some_and(valid_game_launch_hash) {
            return self.error("Provide the exact observed game profile choices hash.", None);
        }
        let expected = match request.get("expectedActiveOwner") {
            Some(value) => match serde_json::from_value::<Option<crate::profile_session::RunOwner>>(value.clone()) {
                Ok(expected) => expected,
                Err(_) => return self.error("Provide the exact observed active owner or null.", None),
            },
            None => return self.error("Provide the exact observed active owner or null.", None),
        };
        authorization.approved_game_launch = true;
        self.request_checked(request, Some(expected), true, Some(authorization))
    }
    /// Protected storage calls retain the original native approval ticket and
    /// exact database incarnation observed when the request was proposed.
    pub(crate) fn mcp_approved_storage(&self, request: Value, expected_epoch: Value, mut authorization: McpAuthorization) -> Value {
        if !matches!(request["command"].as_str(), Some("storage_remove" | "storage_restore"))
            || request["clientId"].as_str() != Some(authorization.client.as_str()) {
            return self.error("MCP approval does not authorize this command or client.", None);
        }
        let Some(epoch) = expected_epoch.as_str().filter(|epoch| !epoch.is_empty()) else {
            return self.error("Provide the exact observed backup database epoch.", None);
        };
        authorization.storage_epoch = Some(epoch.into());
        self.request_checked(request, None, true, Some(authorization))
    }
    /// Native MCP adapters use the same admission boundary as the UI. The
    /// observed owner is compared while admission remains held through dispatch.
    pub(crate) fn mcp_guarded_request(&self, request: Value, expected_owner: Value) -> Value {
        let expected = match serde_json::from_value::<Option<crate::profile_session::RunOwner>>(expected_owner) {
            Ok(expected) => expected,
            Err(_) => return self.error("Provide the exact observed active owner or null.", None),
        };
        self.request_checked(request, Some(expected), true, None)
    }
    fn request_checked(&self, request: Value, expected_owner: Option<Option<crate::profile_session::RunOwner>>, passive_profile_reads: bool, authorization: Option<McpAuthorization>) -> Value {
        let _activity_guard = Self::activity_context_command(&request).then(||self.activity_mutation());
        let activity_action = self.activity.begin(&request);
        let context = self.activity_before(&request);
        let mut response = self.request_dispatch(request.clone(), expected_owner, passive_profile_reads, authorization);
        if self.audit_activity_response(&request, &mut response, context,activity_action.as_ref()) {
            self.observe_activity_session();
        }
        response
    }
    fn request_dispatch(&self, mut request: Value, expected_owner: Option<Option<crate::profile_session::RunOwner>>, passive_profile_reads: bool, authorization: Option<McpAuthorization>) -> Value {
        let command = request["command"].as_str().unwrap_or("");
        // A registry snapshot never waits for profile admission, so Stop/cancel
        // retain their fast path while native takeover owns that lock. Normal
        // dispatch rechecks the captured epoch under its admission guard below.
        let native_authorization = match authorization {
            Some(captured) => Some(captured),
            None => match request["clientId"].as_str().map(|client|self.capture_mcp_authorization(client)).transpose() {
                Ok(captured) => captured.flatten(),
                Err(error) => return self.error(&error, None),
            },
        };
        if native_authorization.is_some() && !self.mcp_runtime_open()
            && !matches!(command, "storage_status" | "storage_restart")
        {
            return self.error("Cockpit is stopped for restore.", None);
        }
        let reviewed_profile_selection =
            command == "profile_select" && (passive_profile_reads || native_authorization.is_some());
        if crate::profile_editor::EditorBridge::handles(command) {
            use crate::profile_editor::mutation::Mutation;
            let Some(authorization) = native_authorization.as_ref().filter(|_| passive_profile_reads) else {
                return self.error("Profiles editor tools require an authenticated MCP requester.", None);
            };
            let authorize = || self.mcp_authorization_guard(Some(authorization));
            let result = match command {
                "profile_editor_begin" => self.profile_editor.open(&request, authorization.clone(), authorize),
                "profile_editor_change" => self.profile_editor.mutate(Mutation::Change, &request, authorization.clone(), authorize),
                "profile_editor_history" => self.profile_editor.mutate(Mutation::History, &request, authorization.clone(), authorize),
                "profile_mounted_save" => self.profile_editor.mutate(Mutation::Save, &request, authorization.clone(), authorize),
                "profile_editor_discard" => self.profile_editor.mutate(Mutation::Discard { allow_dirty: false }, &request, authorization.clone(), authorize),
                _ => self.profile_editor.request(command, &authorization.client, &request, authorize),
            };
            if let Err(error) = self.check_mcp_authorization(Some(authorization)) {
                return self.error(&error, None);
            }
            return match result {
                Ok(data) => json!({"ok":true,"state":{"profileEditor":data}}),
                Err(error) => self.error(&error, None),
            };
        }
        if crate::designer_editor::EditorBridge::handles(command) {
            let Some(authorization) = native_authorization.as_ref().filter(|_| passive_profile_reads) else {
                return self.error("Designer editor tools require an authenticated MCP requester.", None);
            };
            let authorize = || self.mcp_authorization_guard(Some(authorization));
            let result = match command {
                "designer_editor_open" => self.designer_editor.open_request(&authorization.client, &request, authorization.clone(), authorize),
                "designer_editor_edit" => self.designer_editor.edit_request(&authorization.client, &request, authorization.clone(), authorize),
                "designer_editor_discard" => self.designer_discard(&request, authorization, false),
                "designer_editor_prepare_save" | "designer_editor_save" => self.designer_save(command, &request, authorization),
                "designer_editor_upload_begin" | "designer_editor_upload_chunk" =>
                    self.designer_editor.edit_upload(command, &authorization.client, &request, authorize),
                _ => self.designer_editor.request(command, &authorization.client, &request, authorize),
            };
            if command != "designer_editor_save" || result.is_err() {
                if let Err(error) = self.check_mcp_authorization(Some(authorization)) {
                    return self.error(&error,None);
                }
            }
            return match result {
                Ok(data) => json!({"ok":true,"state":{"designerEditor":data}}),
                Err(error) => self.error(&error,None),
            };
        }
        if crate::designer_compiler::Compiler::handles_try(command) {
            let Some(authorization) = native_authorization.as_ref().filter(|_| passive_profile_reads) else {
                return self.error("Designer Try requires an authenticated MCP requester.", None);
            };
            let result = self.designer_compiler.try_request(command, &authorization.client, &request,
                || self.mcp_authorization_guard(Some(authorization)));
            if let Err(error) = self.check_mcp_authorization(Some(authorization)) {
                return self.error(&error,None);
            }
            return match result {
                Ok(data) => json!({"ok":true,"state":{"designerSimulator":data}}),
                Err(error) => self.error(&error,None),
            };
        }
        if crate::designer_compiler::Compiler::handles(command) {
            let Some(authorization) = native_authorization.as_ref().filter(|_| passive_profile_reads) else {
                return self.error("Designer compiler jobs require an authenticated MCP requester.", None);
            };
            let _guard = match self.mcp_authorization_guard(Some(authorization)) {
                Ok(guard) => guard,
                Err(error) => return self.error(&error,None),
            };
            return match self.designer_compiler.request(command, &authorization.client, &request) {
                Ok(data) => json!({"ok":true,"state":{"designerCompiler":data}}),
                Err(error) => self.error(&error,None),
            };
        }
        if command == "optional_driver_utility_launch" {
            return self.error("Driver configuration utility launch requires explicit native approval.", None);
        }
        if command == "optional_dependency_install" {
            return self.error("MCP driver setup requires explicit native approval.", None);
        }
        if command == "optional_dependency_job" {
            if request.as_object().is_none_or(|fields| fields.len() != 3)
                || !request["clientId"].as_str().is_some_and(|client| crate::protocol::identifier(client, 16, 80))
            {
                return self.error("Invalid optional dependency job request.", None);
            }
            return match self.driver_install_read(request["jobId"].as_str().unwrap_or(""), native_authorization.as_ref()) {
                Ok(receipt) => json!({"ok":true,"state":{"optionalDependencyJob":receipt}}),
                Err(error) => self.error(&error,None),
            };
        }
        if command == "optional_dependencies_list" {
            if request.as_object().is_none_or(|fields| fields.len() != 2)
                || !request["clientId"].as_str().is_some_and(|client| crate::protocol::identifier(client, 16, 80))
            {
                return self.error("Invalid optional dependency review request.", None);
            }
            return match self.optional_dependency_installer_review(native_authorization.as_ref()) {
                Ok(review) => json!({"ok":true,"state":{"optionalDependencies":review}}),
                Err(error) => self.error(&error,None),
            };
        }
        if command == "optional_driver_utility_preview" {
            if request.as_object().is_none_or(|fields| fields.len() != 3 || fields.keys().any(|key| !["command", "clientId", "id"].contains(&key.as_str())))
                || !request["clientId"].as_str().is_some_and(|client| crate::protocol::identifier(client, 16, 80))
            {
                return self.error("Invalid driver configuration utility preview request.", None);
            }
            return match self.driver_utility_preview(request["id"].as_str().unwrap_or(""), native_authorization.as_ref()) {
                Ok(preview) => json!({"ok":true,"state":{"driverUtility":preview}}),
                Err(error) => self.error(&error,None),
            };
        }
        if command == "profile_reset" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("Profile library reset requires explicit native approval.", None);
        }
        if command == "profile_reset_preview" {
            if request.as_object().is_none_or(|fields| fields.keys().any(|key| !["command", "clientId"].contains(&key.as_str())))
                || !request["clientId"].as_str().is_some_and(|client| crate::protocol::identifier(client, 16, 80))
            {
                return self.error("Invalid profile library reset preview request.", None);
            }
            return match self.profile_library_reset_preview(native_authorization.as_ref()) {
                Ok(preview) => json!({"ok":true,"state":{"profileLibraryReset":preview}}),
                Err(error) => self.error(&error,None),
            };
        }
        if reviewed_profile_selection && expected_owner.is_none() {
            return self.error("Provide the exact observed active profile owner or null.", None);
        }
        if command == "profile_game_launch"
            && (passive_profile_reads || native_authorization.is_some())
            && !native_authorization.as_ref().is_some_and(|authorization| authorization.approved_game_launch)
        {
            return self.error("MCP game launch requires an explicit approved request.", None);
        }
        // Desktop capability changes cross a human approval boundary. Keep
        // the generic MCP route read-only for these commands; trusted native
        // UI requests continue through the existing desktop dispatcher.
        if (passive_profile_reads || native_authorization.is_some())
            && (matches!(command, "profile_desktop_configure" | "profile_desktop_capture_application")
                || command == "profile_local_settings_save" && request["scope"] == "desktop")
        {
            return self.error("Desktop settings changes require an explicit native approval.", None);
        }
        if matches!(command, "companion_approve" | "companion_pair_approve" | "pair_approve")
            && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP companion pairing requires desktop approval.", None);
        }
        if command == "companion_revoke" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP companion revocation requires desktop approval.", None);
        }
        if command == "companion_prune" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP companion pruning requires desktop approval.", None);
        }
        if command == "companion_usb_flash" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP companion firmware installation requires desktop approval.", None);
        }
        if command == "companion_usb_forget" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP clearing companion USB connection settings requires desktop approval.", None);
        }
        if command == "controller_reassign" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP controller reassignment requires desktop approval.", None);
        }
        if command == "forget" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP forgetting a gateway module requires desktop approval.", None);
        }
        if matches!(command, "action_invoke" | "action_invoke_owned" | "module_usb_actions_invoke" |
            "action_claim" | "action_claim_current" | "action_renew" | "action_release")
            && (passive_profile_reads || native_authorization.is_some())
        {
            return self.error("MCP standalone device actions require desktop approval.", None);
        }
        if matches!(command, "enable" | "disable" | "update-profile" | "register" | "unregister" | "remove" | "apply" | "reconnect" | "save")
            && (passive_profile_reads || native_authorization.is_some())
        {
            return self.error("MCP gateway controller lifecycle and layout changes require desktop approval.", None);
        }
        if command == "controller_forget" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP forgetting a controller requires desktop approval.", None);
        }
        if command == "companion_usb_provision" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP USB companion provisioning requires desktop approval.", None);
        }
        if matches!(command, "companion_enable" | "companion_disable" | "companion_listener_save" | "companion_server_start" | "companion_server_stop")
            && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP companion listener settings require desktop approval.", None);
        }
        if command == "profile_retired_recovery_acknowledge"
            && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP acknowledgement of uncertain retained output requires native human approval.", None);
        }
        if command == "game_integration_remove" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP integration removal requires desktop approval.", None);
        }
        if command == hid_recording_approval::DISCARD
            && (passive_profile_reads || native_authorization.is_some())
        {
            return self.error("MCP HID recording discard requires desktop approval.", None);
        }
        if matches!(command, "module_usb_config_reset" | "module_usb_config_discard")
            && (passive_profile_reads || native_authorization.is_some())
        {
            return self.error("MCP USB configuration reset and discard require desktop approval.", None);
        }
        if matches!(command, "config_reset" | "config_discard")
            && (passive_profile_reads || native_authorization.is_some())
        {
            return self.error("MCP CAN configuration reset and discard require desktop approval.", None);
        }
        if command == "can_input_inspect" {
            let result = (|| -> Result<Value, String> {
                if self.closed.load(Ordering::Acquire) || request.to_string().len() > 512 {
                    return Err("Invalid CAN inspection request or closed Cockpit.".into());
                }
                self.check_mcp_authorization(native_authorization.as_ref())?;
                let (gateway, module) = request["topic"].as_str()
                    .and_then(crate::stm32_panel_observations::route_topic)
                    .ok_or("Invalid CAN input observation topic.")?;
                let gateway = format!("stm32:{gateway}");
                let capture = self.can_input_capture(&gateway, module)?;
                let state = self.profile_panels.can_snapshot(&gateway)?;
                let current = state["modules"].as_array().into_iter().flatten().find(|entry| entry["id"] == module);
                let ready = capture.latest(std::time::Instant::now()).filter(|sample| {
                    let route = sample.route;
                    state["connected"] == true && state["epoch"] == route.gateway_epoch
                        && current.is_some_and(|entry| entry["online"] == true && entry["node"] == route.node
                            && entry["sourceNode"] == route.source_node && entry["boot"] == route.boot_session
                            && entry["lease"] == route.lease && entry["configurationGeneration"] == route.configuration_generation)
                });
                Ok(ready.map_or_else(
                    || json!({"status":"unavailable"}),
                    |ready| crate::stm32_panel_observations::preview_payload(&ready, &[]),
                ))
            })();
            return result.map_or_else(|error| self.error(&error, None),
                |preview| json!({"ok":true,"state":{"canInput":preview}}));
        }
        if matches!(command,"profile_read_model_page"|"game_read_model_page"|"workspace_read_model_page"|"system_inventory_read_model_page") {
            if self.closed.load(Ordering::Acquire) || request.to_string().len() > 512
                || !request["clientId"].as_str().is_some_and(|id|crate::protocol::identifier(id,16,80)) {
                return self.error("Invalid read-model page client or closed Cockpit.", None);
            }
            if let Err(error) = self.check_mcp_authorization(native_authorization.as_ref()) { return self.error(&error, None); }
            let system_page=command=="system_inventory_read_model_page";
            if system_page && (passive_profile_reads || native_authorization.is_some()) {
                return self.error("Devices prepared pages are available only to the local UI. Use system_inventory for MCP inspection.", None);
            }
            let game_page=command=="game_read_model_page";
            let workspace_page=command=="workspace_read_model_page";
            request.as_object_mut().expect("page request object").remove("clientId");
            let result=if system_page{self.system_inventory.read_model_page(&request)}else if workspace_page{self.workspace.page(&request)}else if game_page{self.game_read_models.page(&request)}else{self.profile_read_models.page(&request)};
            return match result {
                Ok(page) => if system_page{json!({"ok":true,"state":{"systemInventoryReadModelPage":page}})}else if workspace_page{json!({"ok":true,"state":{"workspaceReadModelPage":page}})}else if game_page{json!({"ok":true,"state":{"gameReadModelPage":page}})}else{json!({"ok":true,"state":{"profileReadModelPage":page}})},
                Err(error) => json!({"ok":false,"error":error}),
            };
        }
        if command=="workspace_client_renew" {
            if self.closed.load(Ordering::Acquire)||request.to_string().len()>512
                ||!request.as_object().is_some_and(|o|o.len()==3&&o.keys().all(|key|["command","clientId","gatewayId"].contains(&key.as_str())))
                ||!request["clientId"].as_str().is_some_and(|id|crate::protocol::identifier(id,16,80)) {
                return json!({"ok":false,"error":"Invalid workspace lease request."});
            }
            if let Err(error)=self.check_mcp_authorization(native_authorization.as_ref()){return json!({"ok":false,"error":error});}
            let id=request["gatewayId"].as_str().unwrap_or("");
            let adapter=self.sessions.lock().unwrap_or_else(|p|p.into_inner()).get(id).cloned();
            let Some(adapter)=adapter else{return json!({"ok":false,"error":"Unknown gateway session."});};
            let admission = self.workspace_renewal_admission(native_authorization);
            return match adapter.renew_workspace_client(request["clientId"].as_str().unwrap(), admission){
                Ok(ids)=>json!({"ok":true,"state":{"workspaceRenewal":{"gatewayId":id,"claimedModules":ids}}}),
                Err(error)=>json!({"ok":false,"error":error}),
            };
        }
        if matches!(command,"activity_query"|"activity_clear"|"activity_settings_get"|"activity_settings_save") { return self.activity_request(&request,native_authorization.as_ref(),passive_profile_reads); }
        if command == "storage_restart" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP storage restart requires an explicit approved request.", None);
        }
        if matches!(command, "storage_remove" | "storage_restore")
            && (passive_profile_reads || native_authorization.is_some())
            && !native_authorization.as_ref().is_some_and(|authorization| authorization.storage_epoch.is_some())
        {
            return self.error("MCP backup removal and restore require an explicit approved request.", None);
        }
        if matches!(command,"storage_status"|"storage_create"|"storage_cancel_create"|"storage_remove"|"storage_restore"|"storage_restart"){return self.storage_request(&request,native_authorization.as_ref());}
        if matches!(command, "device_actions_list" | "device_actions_state") {
            if let Err(error) = self.check_mcp_authorization(native_authorization.as_ref()) {
                return self.error(&error, None);
            }
            return match self.standalone_actions_request(&request) {
                Ok(evidence) => json!({"ok":true,"state":{"deviceActions":evidence}}),
                Err(error) => self.error(&error, None),
            };
        }
        if matches!(command, "gateway_controller_preview" | "gateway_layout_preview") {
            if let Err(error) = self.check_mcp_authorization(native_authorization.as_ref()) {
                return self.error(&error, None);
            }
            let gateway = request["gatewayId"].as_str().unwrap_or_default();
            let action = if command == "gateway_layout_preview" { "apply" }
                else { request["action"].as_str().unwrap_or_default() };
            let module = request["moduleId"].as_str();
            return match self.gateway_controller_lifecycle_preview(gateway, action, module) {
                Ok(evidence) => json!({"ok":true,"state":{"gatewayControllerLifecycle":evidence}}),
                Err(error) => self.error(&error, None),
            };
        }
        if command == "gateway_module_forget_preview" {
            if let Err(error) = self.check_mcp_authorization(native_authorization.as_ref()) {
                return self.error(&error, None);
            }
            let gateway = request["gatewayId"].as_str().unwrap_or_default();
            let module = request["moduleId"].as_str().unwrap_or_default();
            return match self.gateway_module_forget_evidence(gateway, module) {
                Ok(mut evidence) => {
                    strip_gateway_cleanup_proof(&mut evidence);
                    json!({"ok":true,"state":{"gatewayModuleForget":evidence}})
                }
                Err(error) => self.error(&error, None),
            };
        }
        if command == "device_cleanup_review" {
            let client = request["clientId"].as_str().unwrap_or_default();
            return match self.device_cleanup_review(&request["target"], client, native_authorization.as_ref()) {
                Ok(review) => json!({"ok":true,"state":{"deviceCleanup":review}}),
                Err(error) => self.error(&error, None),
            };
        }
        if command == "gateway_history_preview" {
            let id = request["id"].as_str().unwrap_or_default();
            let client = request["clientId"].as_str().unwrap_or_default();
            return self.device_history_response(self.gateway_history_preview(id, client, native_authorization.as_ref()));
        }
        if command == "gateway_history_remove" {
            return self.error("Removing aggregate gateway history requires desktop approval.", None);
        }
        if command == "device_history_preview" {
            let id = request["id"].as_str().unwrap_or("");
            let client = request["clientId"].as_str().unwrap_or("");
            return self.device_history_response(self.device_history_preview(id, client, native_authorization.as_ref()));
        }
        if command == "device_history_remove" {
            return self.error("Removing device history through MCP requires desktop approval.", None);
        }
        if matches!(command,"ui_preferences_get"|"ui_preferences_save") {
            if self.closed.load(Ordering::Acquire)||!request["clientId"].as_str().is_some_and(|s|crate::protocol::identifier(s,16,80)){return self.error("Invalid UI settings client or closed cockpit.",None);}
            let _admission=self.profile_admission.read().unwrap_or_else(|p|p.into_inner());
            if let Err(error)=self.check_mcp_authorization(native_authorization.as_ref()){return self.error(&error,None);}
            if command == "ui_preferences_save" && request["key"] == "remembered" && (passive_profile_reads || native_authorization.is_some()) {
                return self.error("Use the approved device history removal workflow from MCP.", None);
            }
            let remembered=(command=="ui_preferences_save"&&request["key"]=="remembered").then(||self.ui_preferences.cached("remembered"));
            return match self.ui_preferences.request(&request){Ok(settings)=>{
                if let Some(before)=remembered {self.activity.remembered_changes(&before,&settings["value"],&request);}
                if command=="ui_preferences_save"&&request["key"]=="game-process-events" {self.games.process_event_preference_changed();}
                json!({"ok":true,"state":{"uiPreferences":settings}})
            },Err(error)=>self.error(&error,None)};
        }
        // Widget sources are shared metadata; saving never enters output ownership.
        if matches!(command,"designer_workspace_read"|"designer_workspace_write"|"widget_library_get"|"widget_library_merge"|"widgets_list"|"widget_get"|"widget_save") {
            if self.closed.load(Ordering::Acquire)||!request["clientId"].as_str().is_some_and(|s|crate::protocol::identifier(s,16,80)){return self.error("Invalid widget client or closed cockpit.",None);}
            let _admission=self.profile_admission.read().unwrap_or_else(|p|p.into_inner());
            if let Err(error)=self.check_mcp_authorization(native_authorization.as_ref()){return self.error(&error,None);}
            return match self.widget_library.request(&request){Ok(widgets)=>if command.starts_with("designer_workspace_"){json!({"ok":true,"state":{"designerWorkspace":widgets}})}else if command=="widget_save"{json!({"ok":true,"state":{"widgetSaved":widgets}})}else{json!({"ok":true,"state":{"widgetLibrary":widgets}})},Err(error)=>self.error(&error,None)};
        }
        // Activation progress and cancellation remain responsive while takeover
        // owns the admission/coordinator locks. These APIs never claim outputs.
        if matches!(command,"profile_activation_status"|"profile_activation_cancel"|"profile_activation_current") {
            return self.profile_activation_request(&request, native_authorization.as_ref());
        }
        // Passive state and client-library discovery retain request validation
        // without holding profile/game admission during metadata reads.
        if command=="game_metadata_get" {
            if self.closed.load(Ordering::Acquire) {return self.error("Cockpit gateway manager has closed.",None);}
            if request.to_string().len()>8192||!request["clientId"].as_str().is_some_and(|id|crate::protocol::identifier(id,16,80)) {
                return self.error("Invalid game metadata request.",None);
            }
            return match self.games.metadata_details(&request) {
                Ok(metadata)=>{
                    if let Err(error)=self.check_mcp_authorization(native_authorization.as_ref()) {return self.error(&error,None);}
                    if self.closed.load(Ordering::Acquire) {return self.error("Cockpit gateway manager has closed.",None);}
                    json!({"ok":true,"state":{"gameMetadata":metadata}})
                },
                Err(error)=>self.error(&error,None),
            };
        }
        if matches!(command, "game_artwork_list" | "game_artwork_preview") {
            if request.to_string().len() > 8192 || !request["clientId"].as_str().is_some_and(|id| crate::protocol::identifier(id, 16, 80)) {
                return self.error("Invalid game artwork request.", None);
            }
            return match self.games.artwork_options(&request) {
                Ok(artwork) => json!({"ok":true,"state":{"gameArtwork":artwork}}),
                Err(error) => self.error(&error, None),
            };
        }
        if command == "game_background_preview" {
            if self.closed.load(Ordering::Acquire) { return self.error("Cockpit gateway manager has closed.",None); }
            if request.to_string().len()>65_536 || !request["clientId"].as_str().is_some_and(|id|crate::protocol::identifier(id,16,80))
                || request.as_object().is_none_or(|object| object.keys().any(|key| !["command", "clientId", "path", "url"].contains(&key.as_str())))
                || request.get("path").is_some_and(|value| !value.is_string())
                || request.get("url").is_some_and(|value| !value.is_string()) {
                return self.error("Invalid background image preview request.",None);
            }
            return match crate::game_artwork::preview(request["path"].as_str(), request["url"].as_str()) {
                Ok(image) => { let mut games = self.games.status(); games["backgroundPreview"] = json!({"image":image}); json!({"ok":true,"state":{"games":games}}) }
                Err(error) => self.error(&error,None),
            };
        }
        if command == "game_process_monitor_cancel" {
            return self.process_monitor_cancel_request(&request, native_authorization.as_ref());
        }
        if command == "game_process_monitor_enable" && (passive_profile_reads || native_authorization.is_some()) {
            return self.error("MCP process monitoring requires desktop approval.", None);
        }
        if matches!(command, "game_get_state" | "game_discovery_start") {
            return self.request_inner_at(request, None, native_authorization.as_ref(), passive_profile_reads);
        }
        if matches!(command, "game_tag_definitions_save" | "game_tags_save" | "game_add" | "game_save"|"game_rescan" | "game_remove" | "game_background_save" | "game_discovery_apply" | "game_installation_select") {
            return self.game_metadata_request_at(&request, native_authorization.as_ref(), passive_profile_reads || native_authorization.is_some());
        }
        // Passive game inspection cannot delay profile takeover or emergency
        // cleanup while a large installed SDK catalogue is being paged.
        if command == "game_telemetry_inspect" {
            if self.closed.load(Ordering::Acquire) { return self.error("Cockpit gateway manager has closed.",None); }
            if request.to_string().len()>65_536 || !request["clientId"].as_str().is_some_and(|id|crate::protocol::identifier(id,16,80)) {
                return self.error("Invalid telemetry inspection client or request.",None);
            }
            return match self.inspect_game_telemetry(&request) {
                Ok(telemetry)=>json!({"ok":true,"state":{"gameTelemetry":telemetry}}),
                Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
            };
        }
        // System observation is independent of profile ownership, recovery,
        // learning and game admission. It only opens read-only native handles.
        if command == "system_inventory" {
            if self.closed.load(Ordering::Acquire) { return self.error("Cockpit gateway manager has closed.",None); }
            return match self.system_inventory.request(&request, &self.controllers, |sources| {
                self.system_controller_associations(sources)
            }) {
                Ok(inventory) => json!({"ok":true,"state":{"systemInventory":inventory}}),
                Err(error) => json!({"ok":false,"error":error}),
            };
        }
        if command.starts_with("mapping_") || command.starts_with("dcs_") || command.starts_with("integration_") || command.starts_with("game_profile_") || matches!(command, "companion_feedback_routes" | "companion_game_capture" | "game_activate" | "game_launch" | "game_deactivate" | "controller_visibility_apply" | "controller_visibility_launch") {
            return self.error("Independent configuration and starts are retired. Use the unified applied profile graph; provider settings belong in game details. Retained ownership has explicit cleanup controls.", None);
        }
        // Discovery retries are lower priority than an already pending profile,
        // including its initial off-lock preparation before any owner exists.
        // Explicit gateway controls retain the normal cancellation semantics.
        if request["background"]==true && matches!(command,"connect"|"start")
            && self.profile_pending.load(Ordering::Acquire)!=0 {
            return self.error("Automatic gateway connection is waiting for pending profile activation to finish.",request["gatewayId"].as_str());
        }
        // Background gateway reconnects can request an independent write while
        // an applied profile owns the device. Reject that forbidden operation
        // before it invalidates an unrelated Save or vehicle preparation. The
        // dispatch guard below still rechecks ownership under admission; native
        // profile controls and explicit recovery transports keep their fences.
        if learning_interrupt(&request) {
            if let Some(operation) = profile_guard_operation(command).filter(|operation| !operation.starts_with("profile_")) {
                let coordinator = self.profile_session.lock().unwrap_or_else(|p|p.into_inner());
                if let Err(error) = coordinator.guard_request(operation) {
                    if recovery_transport::operation(command).is_none()
                        || !recovery_transport::recovery_only(coordinator.status()) {
                        return self.error(&error, None);
                    }
                }
            }
        }
        // An admitted independent write and a profile takeover cannot overlap.
        // The native host addresses its existing owners directly after this
        // boundary; it never re-enters Manager while holding the writer lock.
        let publication_transport=matches!(command,"companion_publish_begin"|"companion_publish_chunk"|"companion_publish_commit"|"companion_publish_abort"|"companion_prune");
        let editor_save = request["command"] == "profile_editor_save";
        let panel_save=request["command"]=="companion_publish_commit"&&request["companion"]["saveAsLatest"]!=false;
        let save_running = editor_save && {
            let session = self.profile_session.lock().unwrap_or_else(|p|p.into_inner());
            let status = session.status();
            matches!(status.state, crate::profile_session::State::Running | crate::profile_session::State::Degraded)
                && status.owner.as_ref().is_some_and(|owner| request["document"]["id"] == owner.profile_id)
        };
        let profile_mutation = editor_save || panel_save || request["command"].as_str().is_some_and(|command| command.starts_with("profile_desktop_") && !matches!(command,"profile_desktop_status"|"profile_desktop_preview"|"profile_desktop_audit_checkpoint"|"profile_desktop_audit_marker")) || matches!(request["command"].as_str(), Some("profile_draft_save" | "profile_local_settings_save" | "game_installation_select" | "game_integration_settings_save" | "profile_apply" | "profile_game_launch" | "profile_stop" | "profile_recover" | "profile_select" | "profile_selection_mode" | "profile_game_rule_save" | "profile_game_rule_remove" | "profile_game_preference_save" | "profile_game_preference_remove" | "profile_retired_recovery_recover" | "profile_retired_recovery_acknowledge" | "profile_retired_recovery_provision_recover" | "profile_retired_recovery_provision_cancel" | "integration_stop" | "dcs_stop" | "controller_visibility_restore"));
        // Created before admission guards so notification follows their release,
        // including staged Apply's early-return paths.
        let _wake = profile_mutation.then(|| WakeProfileOnDrop(&self.profile_wake));
        let automatic_control = match request["command"].as_str().unwrap_or("") {
            "profile_desktop_stop" => "profile_stop",
            "profile_desktop_configure" => "profile_stop",
            "profile_desktop_recover" => "profile_recover", other => other,
        };
        let staging = editor_save || panel_save || matches!(request["command"].as_str(), Some("profile_apply" | "profile_game_launch"));
        let learning_start=request["command"]=="profile_input_learn_start";
        let learning_passive=matches!(request["command"].as_str(),Some("profile_input_learn_status"|"profile_input_learn_cancel"));
        let interrupt=save_running || (!reviewed_profile_selection && learning_interrupt(&request));
        let tracked_activation=command=="profile_apply"&&request.get("activationId").is_some();
        let cleanup = matches!(command, "profile_stop" | "profile_recover");
        if editor_save {
            if let Some(expected) = &expected_owner {
                let check = self.profile_session.lock().unwrap_or_else(|p|p.into_inner()).check_expected_owner(expected);
                if let Err(error) = check { return self.error(&error, None); }
            }
        }
        let (_policy, _pending, arrival_epoch, cleanup) = {
            let _authorized = match self.mcp_authorization_guard(native_authorization.as_ref()) {
                Ok(guard) => guard,
                Err(error) => return self.error(&error, None),
            };
            let policy = self.profile_automatic.begin_control(automatic_control);
            self.profile_automatic.control(automatic_control);
            let pending = if staging && !panel_save {
                self.profile_pending.fetch_add(1, Ordering::AcqRel);
                Some(PendingProfileApply(&self.profile_pending))
            } else {
                None
            };
            let arrival_epoch = if tracked_activation {
                match self.begin_profile_activation(&request) {
                    Ok(epoch) => Some(epoch),
                    Err(error) => return self.error(&error, None),
                }
            } else if interrupt {
                Some(self.invalidate_learning())
            } else if editor_save || panel_save {
                Some(self.profile_admission_epoch.load(Ordering::Acquire))
            } else {
                None
            };
            let cleanup = cleanup.then(|| {
                let epoch = arrival_epoch.unwrap_or_else(|| self.profile_admission_epoch.load(Ordering::Acquire));
                (epoch, self.begin_profile_cleanup(&mut request, epoch))
            });
            (policy, pending, arrival_epoch, cleanup)
        };
        if let Some((epoch, operation)) = cleanup {
            let response={
                let _profile=self.profile_admission.write().unwrap_or_else(|p|p.into_inner());
                if let Err(error)=self.check_mcp_authorization(native_authorization.as_ref()) {
                    let response=self.error(&error,None);
                    if let Some(operation)=operation.as_deref(){self.finish_profile_activation(operation,&response);}
                    return response;
                }
                if interrupt {self.invalidate_learning();}
                let _game=self.game_admission.read().unwrap_or_else(|p|p.into_inner());
                let response=self.request_inner_at(request,Some(epoch),native_authorization.as_ref(),passive_profile_reads);
                // Publish cleanup completion before a later activation can
                // acquire the coordinator for slow device preparation.
                if let Some(operation)=operation.as_deref(){self.finish_profile_activation(operation,&response);}
                response
            };
            return response;
        }
        if staging && !editor_save&&!panel_save {
            let _admission=self.profile_admission.write().unwrap_or_else(|p|p.into_inner());
            if let Err(error)=self.check_mcp_authorization(native_authorization.as_ref()) {
                let response=self.error(&error,None);
                if tracked_activation {if let Some(id)=request["activationId"].as_str(){self.finish_profile_activation(id,&response);}}
                return response;
            }
            if arrival_epoch!=Some(self.profile_admission_epoch.load(Ordering::Acquire)) {
                let response=self.error("This staged profile request was cancelled by a newer native control. Submit it again explicitly.",None);
                if tracked_activation {if let Some(id)=request["activationId"].as_str(){self.finish_profile_activation(id,&response);}}
                return response;
            }
        }
        if learning_start||learning_passive {
            return self.request_inner_at(request, None, native_authorization.as_ref(), passive_profile_reads);
        }
        let _profile_write = (profile_mutation && !staging).then(|| self.profile_admission.write().unwrap_or_else(|p| p.into_inner()));
        let _profile_read = (!profile_mutation&&!publication_transport).then(|| self.profile_admission.read().unwrap_or_else(|p| p.into_inner()));
        if let Err(error) = self.check_mcp_authorization(native_authorization.as_ref()) {
            return self.error(&error, None);
        }
        if request["command"] == "controller_vjoy_debug_open" {
            if let Err(error) = self.guard_driver_install_idle() {
                return self.error(&error, None);
            }
        }
        if let Some(expected) = expected_owner.as_ref() {
            if let Err(error) = self.profile_session.lock().unwrap_or_else(|p|p.into_inner()).check_expected_owner(expected) {
                if reviewed_profile_selection {
                    return self.error("The active profile owner does not match the reviewed owner. Refresh profile_status.", None);
                }
                return self.error(&error, None);
            }
        }
        if request["command"] == "controller_visibility_restore" && expected_owner.is_some() {
            let visibility = match self.controllers.request(&json!({
                "command":"controller_visibility_status","sourceId":request["sourceId"]
            })) {
                Ok(status) => status["visibility"].clone(),
                Err(error) => return self.error(&error, None),
            };
            let active_job = [&visibility["launch"]["job"], &visibility["job"]]
                .into_iter().find(|job| job["active"] == true);
            let matches_target = if let Some(job) = active_job {
                request["jobId"].is_string() && request["jobId"] == job["jobId"]
            } else {
                request["sessionId"].is_string() && request["sessionId"] == visibility["recovery"]["id"]
                    && visibility["recovery"]["required"] == true
            };
            if !matches_target {
                return self.error("The visibility job or recovery session changed. Inspect its exact current identity before restoring.", None);
            }
        }
        if interrupt&&!staging{self.invalidate_learning();}
        // Slow read-only staging holds neither admission lock. Final takeover
        // acquires profile then game admission together in the established order.
        if staging {
            let activation=request["activationId"].as_str().filter(|_|tracked_activation).map(str::to_owned);
            let response=self.request_inner_at(request,arrival_epoch,native_authorization.as_ref(),passive_profile_reads);
            if let Some(activation)=activation {self.finish_profile_activation(&activation,&response);}
            return response;
        }
        // Starting a game waits for manual requests admitted before it. Normal
        // requests share this lock, preserving independent gateway workers.
        // Coordinator callbacks address adapters directly after admission.
        if request["command"]
            .as_str()
            .is_some_and(|c| c == "profile_local_settings_save" || c.starts_with("game_") && !matches!(c,"game_get_state"|"game_metadata_get"|"game_telemetry_inspect"))
        {
            let _admission = self
                .game_admission
                .write()
                .unwrap_or_else(|p| p.into_inner());
            self.request_inner_at(request,None,native_authorization.as_ref(),passive_profile_reads)
        } else {
            let _admission = self
                .game_admission
                .read()
                .unwrap_or_else(|p| p.into_inner());
            self.request_inner_at(request,None,native_authorization.as_ref(),passive_profile_reads)
        }
    }
    fn request_inner(&self, request: Value) -> Value {self.request_inner_at(request,None,None,false)}
    fn request_inner_at(&self, mut request: Value, native_arrival_epoch: Option<u64>, native_authorization: Option<&McpAuthorization>, passive_profile_reads: bool) -> Value {
        if self.closed.load(Ordering::Acquire) {
            return self.error("Cockpit gateway manager has closed.", None);
        }
        let profile_request = request["command"]
            .as_str()
            .is_some_and(|command| command.starts_with("profile_"));
        let request_limit = if matches!(request["command"].as_str(), Some("profile_editor_save" | "profile_draft_save" | "profile_compile" | "profile_desktop_preview")) {
            PROFILE_EDITOR_REQUEST_LIMIT
        } else if request["command"] == "controller_vjoy_debug_replay" {
            // The native archive limit is 384,000 bytes. Allow the caller identity and paging envelope.
            385_024
        } else if profile_request {
            PROFILE_REQUEST_LIMIT
        } else {
            65_536
        };
        if !request.is_object() || request.to_string().len() > request_limit {
            return self.error("Invalid gateway request.", None);
        }
        if !request["clientId"]
            .as_str()
            .is_some_and(|s| crate::protocol::identifier(s, 16, 80))
        {
            return self.error(
                "Missing Cockpit client identity; reload the application.",
                None,
            );
        }
        let Some(command) = request["command"].as_str().map(str::to_owned) else {
            return self.error("Missing gateway command.", None);
        };
        request.as_object_mut().unwrap().remove("_mcpDebugGeneration");
        if command == "debug_invoke" && (passive_profile_reads || native_authorization.is_some()) {
            let Some(generation) = native_authorization.and_then(|authorization| authorization.epoch) else {
                return self.error("Pico debug changes require a current native MCP authorization generation.", None);
            };
            request["_mcpDebugGeneration"] = json!(generation);
        }
        if matches!(command.as_str(),"connect"|"start") {
            request.as_object_mut().unwrap().remove("background");
        }
        if command.starts_with("mapping_") || command=="companion_feedback_routes" {
            return json!({"ok":false,"error":"Independent mapping authoring, starts and companion feedback routes are retired. Use unified Profiles; retained ownership cleanup remains explicit."});
        }
        if command.starts_with("profile_input_learn_"){return match self.learning_request(&request,native_authorization){Ok(learning)=>json!({"ok":true,"state":{"profileLearning":learning}}),Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()})};}
        let recovery_transport = if let Some(operation) = profile_guard_operation(&command) {
            let coordinator = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
            if let Err(error) = coordinator.guard_request(operation) {
                if recovery_transport::operation(&command).is_some()
                    && recovery_transport::recovery_only(coordinator.status()) {
                    Some(coordinator.status().clone())
                } else {
                    return self.error(&error, None);
                }
            } else { None }
        } else { None };
        if matches!(command.as_str(), "integration_stop" | "dcs_stop" | "controller_visibility_restore") {
            if let Err(error) = self.profile_session.lock().unwrap_or_else(|p| p.into_inner()).stop() { return self.error(&error, None); }
        }
        // Hold the ownership check and its actual worker dispatch together.
        // Numeric firmware owner IDs may match on USB/CAN for one UI client;
        // that does not authorize transferring its existing draft or route.
        let _configuration = matches!(command.as_str(),
            "claim" | "release" | "connect" | "disconnect" | "config_apply" | "config_apply_save" | "config_save" | "config_discard" | "config_reset"
            | "module_usb_claim" | "module_usb_release" | "module_usb_connect" | "module_usb_disconnect" | "module_usb_config_apply" | "module_usb_config_save" | "module_usb_config_discard" | "module_usb_config_reset")
            .then(|| self.configuration_gate.lock().unwrap_or_else(|p|p.into_inner()));
        if self.closed.load(Ordering::Acquire) {
            return self.error("Cockpit gateway manager has closed.", None);
        }
        // Profile documents are independent of gateway inventory and legacy game
        // ownership. Their service never starts an output or restores old stores.
        if command.starts_with("module_usb_") {
            if matches!(command.as_str(), "module_usb_claim" | "module_usb_config_apply" | "module_usb_config_save" | "module_usb_config_reset" | "module_usb_actions_invoke") {
                let usb = self.module_usb.snapshots();
                if let Some(module) = usb.iter().find(|slot| request["key"] == slot.key).and_then(|slot| slot.snapshot.identity.as_ref()) {
                    if let Err(error) = crate::module_configuration_routes::evaluate(&usb, &self.cached_gateways(), &module.module_id) {
                        return json!({"ok":false,"error":error});
                    }
                    if command == "module_usb_claim" {
                        if let Err(error) = crate::module_configuration_routes::guard_usb_writer(&module.module_id, &self.configuration_claims()) {
                            return json!({"ok":false,"error":error});
                        }
                    }
                }
            }
            return match self.module_usb.request(&request) {
                Ok(module_usb) => json!({"ok":true,"state":{"moduleUsb":module_usb}}),
                Err(error) => json!({"ok":false,"error":error.chars().take(256).collect::<String>()}),
            };
        }
        if command == "profile_dcs_vehicle_resource" {
            let result = (|| {
                if request.as_object().is_none_or(|object| object.keys().any(|key| !["command", "clientId", "vehicleId"].contains(&key.as_str()))) {
                    return Err("Unsupported aircraft catalogue request field.".to_owned());
                }
                let vehicle = request["vehicleId"].as_str().ok_or("Choose a DCS aircraft.")?;
                let module = self.games.register_dcs_vehicle_catalogue(vehicle)?;
                self.profile_resources.refresh_native()?;
                self.profile_resources.dcs_vehicle_authoring_resource(&module)
            })();
            return match result {
                Ok(resource) => json!({"ok":true,"state":{"profileResources":{"resource":resource}}}),
                Err(error) => json!({"ok":false,"error":error.chars().take(256).collect::<String>()}),
            };
        }
        if command.starts_with("profile_resources_") {
            request.as_object_mut().unwrap().remove("clientId");
            return match self.profile_resources.request(&request) {
                Ok(resources) => json!({"ok":true,"state":{"profileResources":resources}}),
                Err(error) => json!({"ok":false,"error":error.chars().take(256).collect::<String>()}),
            };
        }
        if matches!(command.as_str(), "profile_compile" | "profile_compilation_inspect" | "profile_desktop_preview") {
            request.as_object_mut().unwrap().remove("clientId");
            return match self.profile_compilation.request(&request, |document, draft_assignments| {
                if let Some(assignments) = draft_assignments {
                    // New/unsaved drafts have no saved identity requirement.
                    // This is a cached preview, never a save or Apply authority.
                    let read_only = self.profiles.lock().unwrap_or_else(|p| p.into_inner())
                        .compile_source(osg_profiles::DEFAULT_PROFILE_ID)?.2;
                    let mut snapshot = self.profile_resources.snapshot_for_compile(assignments)?;
                    if !document.companion_assignments.is_empty() {
                        crate::profile_session_host::NativeProfileHost::project_companion_preview(&mut snapshot, &self.companion_host.profile_metadata()?, document)?;
                    }
                    crate::profile_compilation::capture_output_capabilities(document, &mut snapshot.backend, self.profile_native,
                        osg_virtual_controller::inspection::current,
                        || self.controllers.request(&json!({"command":"controller_visibility_status"})));
                    crate::profile_session_desktop::capabilities(&mut snapshot.backend,self.profile_native);
                    snapshot.read_only |= read_only;
                    return Ok(snapshot);
                }
                let (stored, mut assignments, read_only) = self.profiles.lock().unwrap_or_else(|p| p.into_inner()).compile_source(&document.id)?;
                if stored.revision != document.revision {
                    return Err("The profile revision changed; reload its saved revision before compiling this draft.".into());
                }
                // Draft removal is reflected in this preview without changing
                // the stored graph or its machine-local assignments.
                assignments.retain(|assignment| document.resources.iter().any(|resource| resource.id == assignment.resource_id));
                for assignment in &mut assignments {
                    let resource = document.resources.iter().find(|resource| resource.id == assignment.resource_id).unwrap();
                    assignment.ports.retain(|port| resource.ports.iter().any(|logical| logical.id == port.profile_port_id));
                }
                let mut snapshot = self.profile_resources.snapshot_for_compile(assignments)?;
                if !document.companion_assignments.is_empty() {
                    crate::profile_session_host::NativeProfileHost::project_companion_preview(&mut snapshot, &self.companion_host.profile_metadata()?, document)?;
                }
                crate::profile_compilation::capture_output_capabilities(document, &mut snapshot.backend, self.profile_native,
                    osg_virtual_controller::inspection::current,
                    || self.controllers.request(&json!({"command":"controller_visibility_status"})));
                crate::profile_session_desktop::capabilities(&mut snapshot.backend,self.profile_native);
                snapshot.read_only |= read_only;
                if read_only { snapshot.inventory_diagnostics.push("The profile library is read-only; repair its storage before activation.".into()); }
                Ok(snapshot)
            }) {
                Ok(compilation) => if command=="profile_desktop_preview" {json!({"ok":true,"state":{"profileDesktopPreview":compilation}})}else{json!({"ok":true,"state":{"profileCompilation":compilation}})},
                Err(error) => json!({"ok":false,"error":error.chars().take(256).collect::<String>()}),
            };
        }
        if matches!(command.as_str(),"profile_debug_controller_status"|"profile_debug_controller_input") {
            request.as_object_mut().unwrap().remove("clientId");
            let result=crate::profile_debug_controller::Request::parse(&request)
                .and_then(|request|self.dispatch_debug_controller(&request));
            return match result {Ok(state)=>json!({"ok":true,"state":{"debugController":state}}),Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()})};
        }
        if command == "profile_runtime_inspect" {
            request.as_object_mut().unwrap().remove("clientId");
            let result = crate::profile_session::inspection::Request::parse(&request)
                .and_then(|request| self.profile_session.lock().unwrap_or_else(|p| p.into_inner()).inspect(&request));
            return match result {
                Ok(page) => json!({"ok":true,"state":{"profileInspection":page}}),
                Err(error) => json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
            };
        }
        if command == "profile_runtime_topology" {
            request.as_object_mut().unwrap().remove("clientId");
            let result = crate::profile_session::topology::Request::parse(&request)
                .and_then(|request| self.profile_session.lock().unwrap_or_else(|p|p.into_inner()).inspect_topology(&request));
            return match result { Ok(page)=>json!({"ok":true,"state":{"profileTopology":page}}), Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()}) };
        }
        if profile_request {
            request.as_object_mut().unwrap().remove("clientId");
            if command == "profile_select" && (passive_profile_reads || native_authorization.is_some()) {
                return match self.select_reviewed_profile(&request, native_authorization) {
                    Ok(profiles) => json!({"ok":true,"state":{"profiles":profiles}}),
                    Err(error) => self.error(&error, None),
                };
            }
            if matches!(command.as_str(), "profile_local_settings_get" | "profile_local_settings_save") {
                return match self.local_settings_request(&request) {
                    Ok(settings) => json!({"ok":true,"state":{"localSettings":settings}}),
                    Err(error) => json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
                };
            }
            if !passive_profile_reads && matches!(command.as_str(),"profile_get"|"profile_assignments_get"|"profile_list") {
                if let Err(error)=self.refresh_saved_panel_references(){return json!({"ok":false,"error":error});}
            }
            if command == "profile_editor_save" {
                return match self.save_profile_editor(&request, native_arrival_epoch, native_authorization) {
                    Ok(profiles) => json!({"ok":true,"state":{"profiles":profiles}}),
                    Err(error) => json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
                };
            }
            if command == "profile_draft_save" {
                return match self.save_profile_draft(&request) {
                    Ok(profiles) => json!({"ok":true,"state":{"profiles":profiles}}),
                    Err(error) => json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
                };
            }
            if command.starts_with("profile_desktop_") {
                return match self.desktop_request(&request) { Ok(desktop)=>json!({"ok":true,"state":{"desktop":desktop}}),Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()}) };
            }
            if command.starts_with("profile_retired_recovery_"){
                return match self.retired_recovery_request(&request){Ok(status)=>json!({"ok":true,"state":{"retiredRecovery":status}}),Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()})};
            }
            if matches!(command.as_str(),"profile_companion_catalogue"|"profile_companion_inspect"){
                return match self.companion_authoring_request(&request){Ok(page)=>json!({"ok":true,"state":{"profileCompanionAuthoring":page}}),Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()})};
            }
            if matches!(command.as_str(),"profile_game_candidates"|"profile_game_preference_save"|"profile_game_preference_remove") {
                return match self.game_candidate_request(&request){Ok(profiles)=>json!({"ok":true,"state":{"profiles":profiles}}),Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()})};
            }
            if matches!(command.as_str(),"profile_automatic_status"|"profile_game_rule_save"|"profile_game_rule_remove"|"profile_selection_mode"){
                return match self.automatic_request(&request){Ok(profiles)=>json!({"ok":true,"state":{"profiles":profiles}}),Err(error)=>json!({"ok":false,"error":error.chars().take(512).collect::<String>()})};
            }
            if matches!(command.as_str(), "profile_apply" | "profile_game_launch" | "profile_stop" | "profile_recover") {
                return match self.profile_session_request(&request,native_arrival_epoch,native_authorization) {
                    Ok(profiles) => json!({"ok":true,"state":{"profiles":profiles}}),
                    Err(error) => json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
                };
            }
            if matches!(command.as_str(),"profile_save"|"profile_assignments_save") {
                if let Err(error)=self.validate_profile_save_request(&request) { return json!({"ok":false,"error":error}); }
            }
            let result = Self::activity_profile_mutation(&mut self.profiles.lock().unwrap_or_else(|p|p.into_inner()),&request);
            return match result {
                Ok(mut profiles) => {
                    if matches!(command.as_str(),"profile_import"|"profile_duplicate"|"profile_save") {
                        if let Err(error)=self.refresh_saved_panel_references(){return json!({"ok":false,"error":error});}
                        if let Some(id)=profiles["document"]["id"].as_str().map(str::to_owned) {
                            if let Ok((document,_,_))=self.profiles.lock().unwrap_or_else(|p|p.into_inner()).compile_source(&id){profiles["document"]=serde_json::to_value(document).unwrap();}
                        }
                        if let Ok(list)=self.profiles.lock().unwrap_or_else(|p|p.into_inner()).request(&json!({"command":"profile_list"})){profiles["profiles"]=list["profiles"].clone();}
                    }
                    if command=="profile_select"&&request["selectionSource"]=="manual"{
                        if let Err(error)=self.automatic_manual_pin(request["id"].as_str().unwrap_or("")){return json!({"ok":false,"error":error});}
                    }
                    self.decorate_profile_session(&mut profiles); json!({"ok":true,"state":{"profiles":profiles}})
                },
                Err(error) => json!({"ok":false,"error":error.chars().take(256).collect::<String>()}),
            };
        }
        if command.starts_with("companion_") {
            if let Err(error) = self.games.guard_request(&request) {
                return json!({"ok":false,"error":error});
            }
            let result = if matches!(command.as_str(), "companion_pair_offer" | "companion_pair_cancel" | "companion_inventory" | "companion_status" | "companion_pairing_intent")
                && (passive_profile_reads || native_authorization.is_some()) {
                self.companion_host.request_external(&request)
            } else {
                self.companion_request(&request)
            }.map(|mut state|{
                if command=="companion_publish_commit"&&state["panelSaved"].is_object(){self.apply_saved_panel(&mut state,native_arrival_epoch);}
                state
            });
            return match result {
                Ok(state) => json!({"ok":true,"state":{"companions":state}}),
                Err(error) => {
                    json!({"ok":false,"error":error.chars().take(256).collect::<String>()})
                }
            };
        }
        if command == "game_telemetry_inspect" {
            return match self.inspect_game_telemetry(&request) {
                Ok(telemetry) => json!({"ok":true,"state":{"gameTelemetry":telemetry}}),
                Err(error) => json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
            };
        }
        if command.starts_with("game_") {
            if let Err(error) = self.guard_game_registration(&request) { return self.error(&error, None); }
            let mut response = match self.games.request(&request) {
                Ok(()) => self.decorate(json!({"ok":true,"state":empty_state()}), None),
                Err(error) => self.error(&error, None),
            };
            response["state"]["games"] = self.games.status();
            if response["ok"] == true && matches!(command.as_str(), "game_add" | "game_save"|"game_rescan" | "game_remove" | "game_discovery_apply" | "game_installation_select") {
                self.profile_wake.notify();
            }
            return response;
        }
        if let Err(error) = self.games.guard_request(&request) {
            if !matches!(
                command.as_str(),
                "profile_retired_recovery_provision_cancel"
                    | "controller_visibility_status"
                    | "controller_visibility_inspect"
                    | "controller_visibility_processes"
                    | "controller_visibility_restore"
            ) {
                return self.error(&error, None);
            }
        }
        if command.starts_with("controller_") {
            let result = match command.as_str() {
                "controller_reassign_preview" => self.controller_identity_evidence(ControllerIdentityEdit::Reassign, &request),
                "controller_forget_preview" => self.controller_identity_evidence(ControllerIdentityEdit::Forget, &request),
                _ => self.controllers.request(&request),
            };
            return match result {
                Ok(state) => {
                    let mut response =
                        self.decorate(json!({"ok":true,"state":empty_state()}), None);
                    response["state"]["controllers"] = state;
                    if matches!(command.as_str(), "controller_visibility_enable" | "controller_visibility_save") {
                        self.system_inventory.visibility_committed();
                    } else if matches!(command.as_str(), "controller_visibility_inspect" | "controller_visibility_restore") {
                        self.system_inventory_changed();
                    }
                    response
                }
                Err(error) => self.error(&error, None),
            };
        }
        let backend = match request.get("backend") {
            Some(Value::String(s)) if s == "pico" || s == "stm32" => Some(s.clone()),
            Some(_) => return self.error("Unknown gateway backend.", None),
            None => None,
        };
        let mut id = match request.get("gatewayId") {
            Some(Value::String(s)) => match s
                .split_once(':')
                .and_then(|(b, serial)| canonical_id(b, serial))
            {
                Some(id) => Some(id),
                None => return self.error("Invalid gateway identity.", None),
            },
            Some(_) => return self.error("Invalid gateway identity.", None),
            None => None,
        };
        if id
            .as_ref()
            .zip(backend.as_ref())
            .is_some_and(|(id, b)| id.split_once(':').unwrap().0 != b)
        {
            return self.error("Gateway identity and backend do not match.", id.as_deref());
        }
        if let Some(recovery_status) = recovery_transport {
            // Connect holds the configuration gate above. A new cleanup read
            // cannot replace a live adapter or release any of its claims.
            // The profile admission read lock retains this recovery-only state
            // through dispatch; never invert configuration -> coordinator locks.
            let adapter = id.as_ref().and_then(|id| self.sessions.lock()
                .unwrap_or_else(|p| p.into_inner()).get(id).cloned());
            let transport = adapter.map(|adapter| recovery_transport::Transport {
                connected: adapter.cached_state()["connected"].as_bool(),
                configuration_claims: !adapter.configuration_claims().is_empty(),
                output_activity: adapter.output_activity(),
            });
            if let Err(error) = recovery_transport::admit(&recovery_status, &request, transport) {
                return self.error(&error, id.as_deref());
            }
        }
        if command == "ports" {
            return match self.discover() {
                Ok(_) => self.decorate(json!({"ok":true,"state":empty_state()}), None),
                Err(e) => self.error(&e, None),
            };
        }
        if command == "connect" {
            let ports = match self.discover() {
                Ok(p) => p,
                Err(e) => return self.error(&e, id.as_deref()),
            };
            let selected: Vec<_> = ports
                .iter()
                .filter(|p| {
                    id.as_ref().is_none_or(|id| p["gatewayId"] == *id)
                        && backend.as_ref().is_none_or(|b| p["backend"] == *b)
                        && request.get("port").is_none_or(|path| p["path"] == *path)
                })
                .collect();
            if selected.len() != 1 {
                return self.error(
                    "Select one available gateway whose identity matches its port.",
                    id.as_deref(),
                );
            }
            id = selected[0]["gatewayId"].as_str().map(str::to_owned);
            request["port"] = selected[0]["path"].clone();
        }
        // Only the manager computes transport preference. A caller cannot use a
        // private dispatch flag to bypass a ready direct-USB route.
        request.as_object_mut().unwrap().remove("_directUsbPreferred");
        if command == "claim" {
            if let Some(module) = request["moduleId"].as_str() {
                if let Err(error) = crate::module_configuration_routes::guard_can_writer(module, &self.module_usb.configuration_claims()) {
                    return self.error(&error, id.as_deref());
                }
            }
        }
        if matches!(command.as_str(), "claim" | "config_apply" | "config_save" | "config_reset" | "action_invoke" | "action_claim" | "action_claim_current" | "action_renew" | "action_invoke_owned") {
            if let Some(module) = request["moduleId"].as_str() {
                match crate::module_configuration_routes::evaluate(&self.module_usb.snapshots(), &self.cached_gateways(), module) {
                    Ok(preference) => if command == "claim" { request["_directUsbPreferred"] = json!(preference.direct_usb_preferred); },
                    Err(error) => return self.error(&error, id.as_deref()),
                }
            }
        }
        let (id, adapter) = {
            let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            if self.closed.load(Ordering::Acquire) {
                drop(sessions);
                return self.error("Cockpit gateway manager has closed.", id.as_deref());
            }
            let id = match id {
                Some(id) => id,
                None if sessions.len() == 1 => sessions.keys().next().unwrap().clone(),
                None if sessions.is_empty() && command == "status" => {
                    drop(sessions);
                    return match self.discover() {
                        Ok(_) => self.decorate(json!({"ok":true,"state":empty_state()}), None),
                        Err(e) => self.error(&e, None),
                    };
                }
                None => {
                    drop(sessions);
                    return self.error(
                        "Specify gatewayId when more than one gateway session exists.",
                        None,
                    );
                }
            };
            let gateway_backend = id.split_once(':').unwrap().0;
            if backend.as_ref().is_some_and(|b| b != gateway_backend) {
                drop(sessions);
                return self.error("Gateway identity and backend do not match.", Some(&id));
            }
            let adapter = if command == "connect" {
                if sessions.len()>=workspace::MAX_GATEWAYS&&!sessions.contains_key(&id){drop(sessions);return self.error("Workspace gateway session limit reached.",Some(&id));}
                sessions
                    .entry(id.clone())
                    .or_insert_with(|| self.provider.adapter_with_topology(gateway_backend, &self.serial_topology))
                    .clone()
            } else {
                let Some(adapter) = sessions.get(&id) else {
                    drop(sessions);
                    return self.error(
                        "Unknown gateway session; connect this gateway first.",
                        Some(&id),
                    );
                };
                adapter.clone()
            };
            (id, adapter)
        };
        let _workspace_hold=if command=="disconnect" {match self.workspace.hold(&id){Ok(hold)=>Some(hold),Err(error)=>return self.error(&error,Some(&id))}}else{None};
        adapter.watch_workspace(self.workspace.wake());
        if command == "connect" && self.profile_native {
            adapter.watch_resource_inventory(self.profile_resources.projection_wake());
            adapter.watch_resource_inventory(self.system_inventory.wake());
        }
        request["gatewayId"] = json!(id);
        request.as_object_mut().unwrap().remove("backend");
        let mut response = match &_workspace_hold {Some(hold)=>hold.dispatch(||adapter.request(request)),None=>adapter.request(request)};
        if response["state"]["connected"] == true {
            let backend = id.split_once(':').unwrap().0;
            if response["state"]["gatewaySerial"]
                .as_str()
                .and_then(|s| canonical_id(backend, s))
                .as_deref()
                != Some(&id)
            {
                adapter.shutdown();
                if adapter.output_activity(){let until=std::time::Instant::now()+std::time::Duration::from_millis(crate::output_leases::TTL);let mut retired=self.retired_output_until.lock().unwrap_or_else(|p|p.into_inner());*retired=Some(retired.map_or(until,|old|old.max(until)));}
                let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
                if sessions.get(&id).is_some_and(|a| Arc::ptr_eq(a, &adapter)) {
                    sessions.remove(&id);
                    self.profile_resources.projection_wake().notify();
                }
                drop(sessions);
                return self.error(
                    "Gateway handshake did not match the requested identity.",
                    Some(&id),
                );
            }
        }
        if command=="connect"&&response["ok"]==true {let _=self.workspace.pause(&id,false);}
        if command=="disconnect"&&response["ok"]==true {let _=self.workspace.pause(&id,true);}
        if matches!(command.as_str(), "connect" | "disconnect") { self.system_inventory.changed(); }
        self.workspace.changed();
        self.decorate(response, Some(&id))
    }
    pub(crate) fn system_inventory_changed(&self) { self.system_inventory.changed(); }
    fn system_controller_associations(&self, sources: &osg_controller_input::registry::ResourceInventory) -> Vec<Value> {
        let gateways = self.cached_gateways();
        let ports = self.inventory.lock().unwrap_or_else(|p| p.into_inner()).clone();
        crate::system_inventory::controller_associations(sources, &gateways, &ports, &self.module_usb.snapshots())
    }

    pub fn shutdown(&self) {
        self.shutdown_services(false);
    }

    fn shutdown_services(&self, keep_activity: bool) {
        {
            // Fence backup removal while leaving adapter shutdown free to interrupt requests.
            let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            self.closed.store(true, Ordering::Release);
        }
        self.designer_compiler.shutdown();
        self.designer_editor.shutdown();
        self.profile_editor.shutdown();
        let clients = self.mcp_clients.lock().unwrap_or_else(|p| p.into_inner()).keys().cloned().collect::<Vec<_>>();
        for client in clients {
            crate::xplane::permissions::cancel_approval_client(&client);
        }
        if let Some(publisher) = &self.debug_inputs_observation { self.observations.broker().retire(publisher); }
        self.games.read_model_signal().wake_launch();
        self.workspace.shutdown();
        self.system_inventory.shutdown();
        for adapter in self.sessions.lock().unwrap_or_else(|p|p.into_inner()).values(){adapter.set_workspace_owned(false);}
        self.profile_activations.stop_observation();
        self.profile_read_models.shutdown();
        self.game_read_models.shutdown();
        self.observations.close();
        self.can_input_observations.close();
        self.advance_profile_admission();
        self.profile_closed.store(true,Ordering::Release);
        self.profile_wake.notify();
        self.profile_automatic.wake.notify();
        self.profile_samples.shutdown();
        if let Some(worker)=self.profile_automatic_worker.lock().unwrap_or_else(|p|p.into_inner()).take(){if worker.thread().id()!=std::thread::current().id(){let _=worker.join();}}
        self.profile_learning.shutdown();
        self.profile_closed.store(true, Ordering::Release);
        if let Some(worker) = self.profile_worker.lock().unwrap_or_else(|p| p.into_inner()).take() { let _ = worker.join(); }
        let _ = self.profile_session.lock().unwrap_or_else(|p| p.into_inner()).stop();
        self.activity.session_observer().lock().unwrap_or_else(|p|p.into_inner()).observe(self.profile_session.lock().unwrap_or_else(|p|p.into_inner()).status());
        if !keep_activity {
            self.activity.shutdown();
        }
        self.profile_panels.close();
        self.profile_resources.shutdown();
        self.module_usb.shutdown();
        self.retired_recovery.shutdown();
        self.companion_host.shutdown();
        self.games.shutdown();
        self.controllers.shutdown();
        let sessions =
            std::mem::take(&mut *self.sessions.lock().unwrap_or_else(|p| p.into_inner()));
        // Cancellation/release happens concurrently, bounded by each adapter's own deadlines.
        std::thread::scope(|scope| {
            for adapter in sessions.values() {
                scope.spawn(move || adapter.shutdown());
            }
        });
    }
}
impl Drop for GatewayManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
#[path = "gateways/mcp_run_fencing_tests.rs"]
mod mcp_run_fencing_tests;
#[cfg(test)]
#[path = "gateways/autostart_admission_tests.rs"]
mod autostart_admission_tests;

#[cfg(test)]
#[path = "gateways/mcp_child_authorization_tests.rs"]
mod mcp_child_authorization_tests;

#[cfg(test)]
mod tests {
    use super::*;
    include!("gateways/process_monitor_tests.rs");
    use std::{path::PathBuf, sync::mpsc, time::Duration};
    const CLIENT: &str = "cockpit-fleet-test-client";
    fn wake_source(wake: Arc<ProfileWake>) -> (osg_mapping_host::companions::CompanionProvider,
        osg_mapping_host::companions::NativeFeed, osg_companion_service::SourceToken, Arc<AtomicU64>) {
        use osg_mapping_host::companions::{CompanionProvider, Definition, ControlDefinition, NativeSelection};
        use osg_companion_service::{InputValue, SourceChange, SourceSink, SourceToken};
        let clock = Arc::new(AtomicU64::new(100));
        let captured = clock.clone();
        let provider = CompanionProvider::with_wake(Arc::new(move || captured.load(Ordering::Acquire)),
            Arc::new(move || wake.notify()));
        let definition = Definition { source_id: "wake-panel".into(), name: "Wake test".into(),
            publication_hash: format!("sha256:{}", "a".repeat(64)), controls: vec![ControlDefinition {
                id: "button".into(), kind: osg_mapping::profile::Kind::Button,
                fallback: osg_mapping::profile::Value::Button(false),
            }] };
        provider.register_definition(definition.clone()).unwrap();
        let token = SourceToken { source_id: definition.source_id.clone(), session_id: "wake-session".into(),
            generation: 1, publication_hash: definition.publication_hash.clone() };
        provider.baseline(&token, 0, &[SourceChange { control_id: "button".into(), value: InputValue::Button(false) }]).unwrap();
        let mut feed = provider.subscribe_native(&[NativeSelection { definition, controls: vec!["button".into()] }]).unwrap();
        feed.baseline().unwrap();
        (provider, feed, token, clock)
    }
    fn wake_change(provider: &osg_mapping_host::companions::CompanionProvider,
        token: &osg_companion_service::SourceToken, sequence: u64, pressed: bool) {
        use osg_companion_service::{InputValue, SourceChange, SourceSink};
        provider.changes(token, sequence, &[SourceChange { control_id: "button".into(),
            value: InputValue::Button(pressed) }]).unwrap();
    }
    fn wake_values(feed: &mut osg_mapping_host::companions::NativeFeed) -> Vec<bool> {
        feed.poll().unwrap().into_iter().flat_map(|frame| frame.changes).map(|change| {
            let osg_mapping::profile::Value::Button(value) = change.value else { panic!("expected button"); };
            value
        }).collect()
    }
    #[test]
    fn profile_wake_without_service_timer_waits_for_committed_notification() {
        let wake = Arc::new(ProfileWake::default());
        let worker_wake = wake.clone();
        let (ready, entered) = std::sync::mpsc::sync_channel(1);
        let (done, finished) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            let observed = worker_wake.observed();
            ready.send(()).unwrap();
            while worker_wake.observed() == observed {
                worker_wake.wait_scheduled(observed, None);
            }
            done.send(worker_wake.observed()).unwrap();
        });
        wake.bind_thread(worker.thread().clone()).unwrap();
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(finished.recv_timeout(Duration::from_millis(40)).is_err());
        wake.notify();
        assert_eq!(finished.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        worker.join().unwrap();
    }

    #[test]
    fn profile_wake_preserves_committed_frames_before_park_during_poll_and_coalesced_bursts() {
        let wake = Arc::new(ProfileWake::default());
        let (provider, mut feed, token, _) = wake_source(wake.clone());
        let (step, steps) = mpsc::sync_channel(1);
        let (resume, resumed) = mpsc::sync_channel(1);
        let worker_wake = wake.clone();
        let worker = std::thread::spawn(move || {
            for (label, expected) in [("before-park", vec![true, false]), ("during-poll", vec![true]),
                ("burst", vec![false, true, false])] {
                let observed = worker_wake.observed();
                assert!(wake_values(&mut feed).is_empty());
                step.send(label).unwrap();
                resumed.recv_timeout(Duration::from_secs(5)).unwrap();
                // Model an IPC wait consuming the thread's park token after the
                // source drain. Its committed admission epoch must still win.
                std::thread::park_timeout(Duration::ZERO);
                assert!(!worker_wake.wait(observed, Duration::from_secs(30)), "{label} lost its committed wake");
                assert_eq!(wake_values(&mut feed), expected, "{label}");
            }
        });
        wake.bind_thread(worker.thread().clone()).unwrap();
        assert_eq!(steps.recv_timeout(Duration::from_secs(5)).unwrap(), "before-park");
        wake_change(&provider, &token, 1, true);
        wake_change(&provider, &token, 2, false);
        resume.send(()).unwrap();
        assert_eq!(steps.recv_timeout(Duration::from_secs(5)).unwrap(), "during-poll");
        wake_change(&provider, &token, 3, true);
        resume.send(()).unwrap();
        assert_eq!(steps.recv_timeout(Duration::from_secs(5)).unwrap(), "burst");
        for (sequence, value) in [(4, false), (5, true), (6, false)] { wake_change(&provider, &token, sequence, value); }
        resume.send(()).unwrap();
        worker.join().unwrap();
    }
    #[test]
    fn profile_wake_parked_consumer_drains_real_admissions_and_shutdown_cannot_miss_wake() {
        let wake = Arc::new(ProfileWake::default());
        let (provider, mut feed, token, _) = wake_source(wake.clone());
        let closed = Arc::new(AtomicBool::new(false));
        let worker_closed = closed.clone();
        let worker_wake = wake.clone();
        let (step, steps) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            step.send("waiting-for-input").unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            let mut values = vec![];
            while values.len() < 2 {
                let observed = worker_wake.observed();
                values.extend(wake_values(&mut feed));
                if values.len() < 2 { worker_wake.wait(observed, Duration::from_secs(30)); }
                assert!(std::time::Instant::now() < deadline, "admitted transitions did not wake the consumer");
            }
            assert_eq!(values, [true, false]);
            step.send("waiting-for-close").unwrap();
            loop {
                let observed = worker_wake.observed();
                if worker_closed.load(Ordering::Acquire) { break; }
                worker_wake.wait(observed, Duration::from_secs(30));
            }
            step.send("closed").unwrap();
        });
        wake.bind_thread(worker.thread().clone()).unwrap();
        assert_eq!(steps.recv_timeout(Duration::from_secs(5)).unwrap(), "waiting-for-input");
        // One admission contains both ordered transitions, independent of wake coalescing.
        use osg_companion_service::{InputValue, SourceChange, SourceSink};
        provider.changes(&token, 1, &[SourceChange { control_id: "button".into(), value: InputValue::Button(true) },
            SourceChange { control_id: "button".into(), value: InputValue::Button(false) }]).unwrap();
        assert_eq!(steps.recv_timeout(Duration::from_secs(5)).unwrap(), "waiting-for-close");
        closed.store(true, Ordering::Release);
        wake.notify();
        assert_eq!(steps.recv_timeout(Duration::from_secs(5)).unwrap(), "closed");
        worker.join().unwrap();
    }
    #[test]
    fn profile_wake_fallback_still_expires_native_sources_without_admission_notifications() {
        let wake = Arc::new(ProfileWake::default());
        let (_, mut feed, _, clock) = wake_source(wake.clone());
        let worker_wake = wake.clone();
        let (ready, waiting) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            let initial = worker_wake.observed();
            ready.send(()).unwrap();
            let deadline = std::time::Instant::now() + Duration::from_secs(5);
            loop {
                assert!(worker_wake.wait(initial, Duration::from_millis(5)));
                let frames = feed.poll().unwrap();
                if frames.iter().any(|frame| frame.reason == osg_mapping::engine::Reason::Disconnect) { break; }
                assert!(std::time::Instant::now() < deadline, "fallback did not expire the silent source");
            }
            assert_eq!(worker_wake.observed(), initial, "no admission notification was needed for expiry");
        });
        wake.bind_thread(worker.thread().clone()).unwrap();
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        clock.store(100 + osg_mapping_host::companions::LEASE_US, Ordering::Release);
        worker.join().unwrap();
    }
    #[test]
    fn profile_wake_apply_notification_observes_the_completed_ownership_change() {
        let (manager, _) = setup();
        let runtime = manager.clone();
        let (ready, waiting) = mpsc::sync_channel(1);
        let (done, finished) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            let observed = runtime.profile_wake.observed();
            let (service, deadline) = {
                let coordinator = runtime.profile_session.lock().unwrap();
                (coordinator.service_interval(), coordinator.next_deadline())
            };
            let wait = crate::profile_session::scheduling::service_wait(service, deadline, std::time::Instant::now());
            assert_eq!(wait, None, "An idle coordinator must park without a service timer");
            ready.send(()).unwrap();
            while runtime.profile_wake.observed() == observed {
                runtime.profile_wake.wait_scheduled(observed, wait);
            }
            let coordinator = runtime.profile_session.lock().unwrap();
            assert_eq!(coordinator.status().state, crate::profile_session::State::Running);
            assert!(coordinator.status().owner.is_some());
            done.send(()).unwrap();
        });
        manager.profile_wake.bind_thread(worker.thread().clone()).unwrap();
        waiting.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(request(&manager,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}))["ok"],true);
        let result = finished.recv_timeout(Duration::from_secs(5));
        if result.is_err() { manager.profile_wake.notify(); }
        worker.join().unwrap();
        result.expect("Apply did not wake the idle coordinator");
    }
    #[test]
    fn desktop_controls_cannot_inject_or_accept_browser_process_identity() {
        let (manager, _) = setup();
        let status = request(&manager,"profile_desktop_status",None,json!({}));
        assert_eq!(status["ok"],true,"{status}");
        assert_eq!(status["state"]["desktop"]["enabled"],false);
        assert_eq!(status["state"]["desktop"]["state"],"stopped");
        for (command, fields) in [
            ("profile_desktop_configure",json!({"enabled":true,"scope":{"kind":"desktop-wide"}})),
            ("profile_desktop_capture_application",json!({"pid":42,"path":"forged.exe"})),
            ("profile_desktop_status",json!({"actions":[{"key":4}]})),
        ] {
            let rejected=request(&manager,command,None,fields);
            assert_eq!(rejected["ok"],false,"{rejected}");
        }
        assert_eq!(request(&manager,"profile_desktop_stop",None,json!({}))["ok"],true);
        let stopped=request(&manager,"profile_status",None,json!({}));
        assert_eq!(stopped["state"]["profiles"]["profileSession"]["state"],"stopped");
        assert!(stopped["state"]["profiles"]["profileSession"].get("paused").is_none());
        assert!(stopped["state"]["profiles"]["profileSession"]["owner"].is_null());
        assert_eq!(request(&manager,"profile_desktop_status",None,json!({}))["state"]["desktop"]["enabled"],false);
    }
    #[test]
    fn desktop_audit_rejection_preserves_learning_and_active_profile_ownership() {
        let (manager, source) = learning_manager(None);
        let started = request(&manager,"profile_input_learn_start",None,source);
        assert_eq!(started["ok"],true,"{started}");
        let learn_id = &started["state"]["profileLearning"]["learnId"];
        let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
        let automatic = manager.profile_automatic.view();
        for (command, fields) in [
            ("profile_desktop_audit_checkpoint",json!({})),
            ("profile_desktop_audit_marker",json!({"phase":0})),
            ("profile_desktop_audit_marker",json!({"phase":8})),
        ] {
            let response = request(&manager,command,None,fields);
            assert_eq!(response["ok"],false,"{response}");
            assert!(response["error"].as_str().unwrap().contains("native Windows Cockpit"));
            assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire),epoch);
            assert_eq!(manager.profile_automatic.view(),automatic);
            assert_eq!(request(&manager,"profile_input_learn_status",None,json!({"learnId":learn_id}))["state"]["profileLearning"]["phase"],"listening");
        }
        for phase in [json!(-1),json!(9),json!(0.5),json!("1"),Value::Null] {
            let response = request(&manager,"profile_desktop_audit_marker",None,json!({"phase":phase}));
            assert_eq!(response["ok"],false,"{response}");
            assert!(response["error"].as_str().unwrap().contains("integer from 0 through 8"));
        }
        for command in ["profile_desktop_audit_checkpoint","profile_desktop_audit_marker"] {
            let response = request(&manager,command,None,json!({"phase":0,"enabled":true}));
            assert_eq!(response["ok"],false,"{response}");
            assert!(response["error"].as_str().unwrap().contains("Unknown desktop output request field"));
        }
        let applied = request(&manager,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}));
        assert_eq!(applied["ok"],true,"{applied}");
        let owner = applied["state"]["profiles"]["profileSession"]["owner"].clone();
        let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
        let automatic = manager.profile_automatic.view();
        for (command, fields) in [
            ("profile_desktop_audit_checkpoint",json!({})),
            ("profile_desktop_audit_marker",json!({"phase":1})),
        ] {
            assert_eq!(request(&manager,command,None,fields)["ok"],false);
            assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire),epoch);
            assert_eq!(manager.profile_automatic.view(),automatic);
            let status = request(&manager,"profile_status",None,json!({}));
            assert_eq!(status["state"]["profiles"]["profileSession"]["owner"],owner);
            assert_eq!(status["state"]["profiles"]["profileSession"]["state"],"running");
        }
    }
    const FIRST: &str = "stm32:00112233445566778899aabb";
    const SECOND: &str = "stm32:112233445566778899aabbcc";
    const PICO: &str = "pico:OSG-PICO-0123456789ABCDEF";
    fn port(id: &str, path: &str) -> PortInfo {
        let (backend, serial) = id.split_once(':').unwrap();
        PortInfo {
            path: path.into(),
            serial_number: Some(serial.into()),
            vendor_id: Some(if backend == "pico" { "cafe" } else { "1209" }.into()),
            product_id: Some("4010".into()),
            manufacturer: Some("OpenSimGear".into()),
            friendly_name: Some("OpenSimGear Gateway".into()),
        }
    }
    #[derive(Default)]
    struct MockAdapter {
        panels: crate::stm32_panel_capture::Hub,
        state: Mutex<Value>,
        calls: Mutex<Vec<Value>>,
        retired_debug_inputs: Mutex<Vec<(String, u64)>>,
        closed: AtomicBool,
        entered: AtomicBool,
        blocked: AtomicBool,
        wrong_identity: AtomicBool,
        configuration_claims: Mutex<Vec<crate::module_configuration_routes::WriterPin>>,
        endpoint_activity:crate::output_leases::LeaseActivity,
    }
    impl Adapter for MockAdapter {
        fn retire_debug_inputs(&self, client: &str, generation: u64) {
            self.retired_debug_inputs.lock().unwrap().push((client.into(), generation));
        }
        fn panel_capture(&self, module: &str) -> Result<Arc<crate::stm32_panel_capture::Capture>, String> {
            self.panels.capture(module)
        }
        fn output_activity(&self)->bool{self.endpoint_activity.active()}
        fn cached_state(&self) -> Value { self.state.lock().unwrap().clone() }
        fn configuration_claims(&self) -> Vec<crate::module_configuration_routes::WriterPin> {
            if self.closed.load(Ordering::Acquire) { vec![] } else { self.configuration_claims.lock().unwrap().clone() }
        }
        fn request(&self, request: Value) -> Value {
            self.calls.lock().unwrap().push(request.clone());
            if request["command"] == "wait" {
                self.entered.store(true, Ordering::Release);
                while self.blocked.load(Ordering::Acquire) && !self.closed.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            let mut state = self.state.lock().unwrap();
            if request["command"] == "connect" {
                let id = request["gatewayId"].as_str().unwrap();
                let (backend, serial) = id.split_once(':').unwrap();
                *state = json!({"connected":true,"backend":backend,"gatewaySerial":serial,"modules":[],"claimedModules":[]});
                if self.wrong_identity.load(Ordering::Acquire) {
                    state["gatewaySerial"] = json!("abcdefabcdefabcdefabcdef");
                }
            }
            if request["command"] == "disconnect" {
                state["connected"] = json!(false);
                self.configuration_claims.lock().unwrap().clear();
            }
            if request["command"] == "claim" {
                state["claimedModules"] = json!([request["moduleId"]]);
                self.configuration_claims.lock().unwrap().push(crate::module_configuration_routes::WriterPin {
                    module_id:request["moduleId"].as_str().unwrap().into(),client_id:request["clientId"].as_str().unwrap().into(),boot:10,
                });
            }
            if request["command"] == "release" {
                self.configuration_claims.lock().unwrap().retain(|pin|request["moduleId"] != pin.module_id || request["clientId"] != pin.client_id);
                state["claimedModules"] = json!([]);
            }
            if request["command"] == "config_stage" {
                state["moduleConfigs"][request["moduleId"].as_str().unwrap()] =
                    request["config"].clone();
            }
            let mut reply=state.clone();
            if request["command"] == "events_read" {
                let id=request["moduleId"].as_str().unwrap();
                let events=&mut reply["moduleEvents"][id];
                let after=request["after"].as_u64().unwrap();
                events["events"]=json!(events["events"].as_array().unwrap().iter().filter(|event|event["sequence"].as_u64().unwrap()>after).cloned().collect::<Vec<_>>());
                events["after"]=json!(after);events["next"]=events["head"].clone();events["more"]=json!(false);
            }
            json!({"ok":request["command"] != "fail","state":reply})
        }
        fn shutdown(&self) {
            self.closed.store(true, Ordering::Release);
        }
    }
    struct MockProvider {
        ports: Mutex<Vec<PortInfo>>,
        adapters: Mutex<Vec<Arc<MockAdapter>>>,
        wrong_identity: AtomicBool,
    }
    impl Provider for MockProvider {
        fn ports(&self) -> Result<Vec<PortInfo>, String> {
            Ok(self.ports.lock().unwrap().clone())
        }
        fn adapter(&self, _: &str) -> Arc<dyn Adapter> {
            let adapter = Arc::new(MockAdapter::default());
            adapter.wrong_identity.store(
                self.wrong_identity.load(Ordering::Acquire),
                Ordering::Release,
            );
            self.adapters.lock().unwrap().push(adapter.clone());
            adapter
        }
    }
    pub(super) fn manager_fixture() -> Arc<GatewayManager> { setup().0 }
    #[test]
    fn pico_debug_input_ownership_passes_only_the_current_mcp_generation() {
        assert!(!learning_interrupt(&json!({"command":"debug_invoke","debugOperation":"keepalive"})));
        assert!(learning_interrupt(&json!({"command":"debug_invoke","debugOperation":"axis"})));
        let (manager, provider) = setup();
        assert_eq!(request(&manager, "connect", Some(PICO), json!({}))["ok"], true);
        let adapter = provider.adapters.lock().unwrap()[0].clone();
        let fields = json!({"command":"debug_invoke","clientId":CLIENT,"gatewayId":PICO,
            "debugOperation":"neutral","moduleId":"00112233445566778899aabbccddeeff","boot":1,
            "_mcpDebugGeneration":777});
        assert_eq!(manager.request(fields.clone())["ok"], true);
        assert!(adapter.calls.lock().unwrap().last().unwrap().get("_mcpDebugGeneration").is_none());
        assert_eq!(manager.mcp_guarded_request(fields.clone(), Value::Null)["ok"], false);
        assert_eq!(adapter.calls.lock().unwrap().len(), 2);
        manager.mcp_authorize_client(CLIENT, true);
        assert_eq!(manager.mcp_guarded_request(fields.clone(), Value::Null)["ok"], true);
        assert_eq!(adapter.calls.lock().unwrap().last().unwrap()["_mcpDebugGeneration"], 1);
        manager.mcp_authorize_client(CLIENT, false);
        assert_eq!(*adapter.retired_debug_inputs.lock().unwrap(), vec![(CLIENT.to_owned(), 1)]);
        assert_eq!(manager.mcp_guarded_request(fields.clone(), Value::Null)["ok"], false);
        manager.mcp_authorize_client(CLIENT, true);
        assert_eq!(manager.mcp_guarded_request(fields, Value::Null)["ok"], true);
        assert_eq!(adapter.calls.lock().unwrap().last().unwrap()["_mcpDebugGeneration"], 3);
    }

    #[test]
    fn advancing_profile_admission_wakes_both_waiters() {
        let (manager, _) = setup();
        let wake = Arc::new(osg_streams::NativeWake::default());
        manager.games.read_model_signal().watch_launch(&wake);
        let transition = Arc::new(osg_streams::NativeWake::default());
        manager.games.read_model_signal().watch_profile_admission(&transition);
        let previous = manager.profile_admission_epoch.load(Ordering::Acquire);
        let revision = wake.observed();
        let transition_revision = transition.observed();

        assert_eq!(manager.advance_profile_admission(), previous + 1);
        assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire), previous + 1);
        assert_ne!(wake.observed(), revision);
        assert_ne!(transition.observed(), transition_revision);
    }

    fn setup() -> (Arc<GatewayManager>, Arc<MockProvider>) {
        let provider = Arc::new(MockProvider {
            ports: Mutex::new(vec![
                port(FIRST, "COM1"),
                port(SECOND, "COM2"),
                port(PICO, "COM3"),
            ]),
            adapters: Mutex::new(vec![]),
            wrong_identity: AtomicBool::new(false),
        });
        (
            Arc::new(GatewayManager::with_provider(provider.clone())),
            provider,
        )
    }
    include!("profile_editor_save_tests.rs");
    include!("profile_panel_save_tests.rs");
    include!("profile_activation_tests.rs");
    include!("profile_activation_gateway_tests.rs");
    include!("game_metadata_gateway_tests.rs");
    include!("gateways/approval_authorization_tests.rs");
    include!("wikidata_gateway_tests.rs");
    fn request(manager: &GatewayManager, command: &str, id: Option<&str>, fields: Value) -> Value {
        let mut request = json!({"command":command,"clientId":CLIENT});
        if let Some(id) = id {
            request["gatewayId"] = json!(id);
        }
        for (key, value) in fields.as_object().unwrap() {
            request[key] = value.clone();
        }
        manager.request(request)
    }
    #[test]
    fn unified_profile_documents_do_not_discover_gateways_or_activate_outputs() {
        let (manager, provider) = setup();
        let listed = request(&manager, "profile_list", None, json!({}));
        assert_eq!(listed["ok"], true);
        assert_eq!(listed["state"]["profiles"]["profiles"].as_array().unwrap().len(), 1);
        assert!(listed["state"].get("modules").is_none());
        let created = request(&manager, "profile_create", None, json!({"name":"Flight"}));
        assert_eq!(created["ok"], true);
        let document = &created["state"]["profiles"]["document"];
        let opened = request(&manager, "profile_get", None, json!({"id":document["id"]}));
        assert_eq!(opened["state"]["profiles"]["document"], *document);
        let status = request(&manager, "profile_status", None, json!({}));
        assert_eq!(status["state"]["profiles"]["session"]["selectedProfileId"], osg_profiles::DEFAULT_PROFILE_ID);
        assert_eq!(status["state"]["profiles"]["session"]["state"], "stopped");
        assert!(status["state"]["profiles"]["session"]["appliedSnapshot"].is_null());
        assert_eq!(request(&manager, "profile_apply", None, json!({"id":document["id"]}))["ok"], false);
        assert!(provider.adapters.lock().unwrap().is_empty());
    }
    #[test]
    fn background_gateway_retries_yield_to_initial_preparation_but_explicit_connect_can_cancel_it() {
        for background in [true,false] {
            let (mut manager,provider)=setup();
            let prepare=manager.profile_prepare.clone();
            let (entered,saw_entered)=mpsc::channel();let (release,released)=mpsc::channel();
            let released=Mutex::new(released);
            Arc::get_mut(&mut manager).unwrap().profile_prepare=Arc::new(move|candidate| {
                let staged=prepare(candidate)?;entered.send(()).unwrap();
                released.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();Ok(staged)
            });
            let applying=manager.clone();
            let apply=std::thread::spawn(move||request(&applying,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1})));
            saw_entered.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(manager.profile_session.lock().unwrap().status().owner.is_none(),"The initial profile has no owner during read-only staging");
            let epoch=manager.profile_admission_epoch.load(Ordering::Acquire);
            if background {
                for command in ["connect","start"] {
                    let rejected=request(&manager,command,Some(FIRST),json!({"background":true}));
                    assert_eq!(rejected["ok"],false,"{command}: {rejected}");
                    assert!(rejected["error"].as_str().unwrap().contains("waiting for pending profile"));
                    assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire),epoch);
                    assert!(provider.adapters.lock().unwrap().is_empty(),"A deferred retry must not reach a device worker");
                }
            } else {
                let connected=request(&manager,"connect",Some(FIRST),json!({"background":false}));
                assert_eq!(connected["ok"],true,"{connected}");
                assert!(manager.profile_admission_epoch.load(Ordering::Acquire)>epoch,"Explicit Connect retains last-control-wins authority");
            }
            release.send(()).unwrap();let completed=apply.join().unwrap();
            assert_eq!(completed["ok"],background,"{completed}");
            if background {
                assert!(manager.profile_session.lock().unwrap().status().owner.is_some());
                assert_eq!(request(&manager,"profile_stop",None,json!({}))["ok"],true);
                assert_eq!(request(&manager,"connect",Some(FIRST),json!({"background":true}))["ok"],true,"Idle discovery retries retain their normal behavior");
            } else {
                assert!(completed["error"].as_str().unwrap().contains("cancelled"));
                assert!(manager.profile_session.lock().unwrap().status().owner.is_none());
            }
            let adapters=provider.adapters.lock().unwrap();assert_eq!(adapters.len(),1);
            assert!(adapters[0].calls.lock().unwrap().iter().all(|call|call.get("background").is_none()),"Retry priority metadata belongs to the manager, not firmware");
        }
    }
    #[test]
    fn slow_profile_preflight_keeps_status_and_stop_responsive_without_late_rearm() {
        for operation in ["profile_stop", "profile_recover"] {
            let (mut manager, _) = setup();
            let fields = json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1});
            assert_eq!(request(&manager,"profile_apply",None,fields.clone())["ok"],true);
            let prepare = manager.profile_prepare.clone();
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let release = Mutex::new(release_rx);
            Arc::get_mut(&mut manager).unwrap().profile_prepare = Arc::new(move |candidate| {
                entered_tx.send(()).unwrap();
                release.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
                prepare(candidate)
            });
            let pending = manager.clone();
            let apply = std::thread::spawn(move || request(&pending,"profile_apply",None,fields));
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let (completed_tx, completed_rx) = mpsc::channel();
            let control = manager.clone();
            let control = std::thread::spawn(move || {
                let status = request(&control,"profile_status",None,json!({}));
                // Legacy game-profile writes take the real game writer before
                // the active unified owner rejects their independent mutation.
                let settings = request(&control,"game_profile_save",None,json!({}));
                assert_eq!(settings["ok"],false);
                let fields = json!({});
                let stopped = request(&control,operation,None,fields);
                completed_tx.send((status,stopped)).unwrap();
            });
            let completed = completed_rx.recv_timeout(Duration::from_secs(2));
            release_tx.send(()).unwrap();
            let result = apply.join().unwrap();
            control.join().unwrap();
            let (status,stopped) = completed.expect("Status and emergency control must complete before slow staging is released.");
            assert_eq!(status["state"]["profiles"]["profileSession"]["state"],"running");
            assert_eq!(stopped["ok"],true,"{stopped}");
            assert_eq!(result["ok"],false,"{operation}: {result}");
            assert!(result["error"].as_str().unwrap().contains("cancelled"),"{operation}: {result}");
            let status = request(&manager,"profile_status",None,json!({}));
            assert!(status["state"]["profiles"]["profileSession"]["owner"].is_null());
        }
    }
    #[test]
    fn successful_competing_apply_or_saved_edit_invalidates_the_older_native_stage() {
        for saved_edit in [false,true] {
            let (mut manager, _) = setup();
            let fields = json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1});
            let initial = request(&manager,"profile_apply",None,fields.clone());
            assert_eq!(initial["ok"],true);
            let initial_owner = initial["state"]["profiles"]["profileSession"]["owner"].clone();
            let prepare = manager.profile_prepare.clone();
            let (entered_tx, entered_rx) = mpsc::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let release = Mutex::new(release_rx);
            let first = AtomicBool::new(true);
            Arc::get_mut(&mut manager).unwrap().profile_prepare = Arc::new(move |candidate| {
                if first.swap(false,Ordering::AcqRel) {
                    entered_tx.send(()).unwrap();
                    release.lock().unwrap().recv_timeout(Duration::from_secs(5)).unwrap();
                }
                prepare(candidate)
            });
            let pending = manager.clone();
            let pending_fields = fields.clone();
            let apply = std::thread::spawn(move || request(&pending,"profile_apply",None,pending_fields));
            entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
            let mut retained_owner = initial_owner;
            if saved_edit {
                let mut document = request(&manager,"profile_get",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID}))["state"]["profiles"]["document"].clone();
                document["eligibility"]["gameIds"] = json!(["dcs"]);
                let saved = request(&manager,"profile_save",None,json!({"document":document,"expectedRevision":1}));
                assert_eq!(saved["ok"],true,"{saved}");
            } else {
                let newer = request(&manager,"profile_apply",None,fields);
                assert_eq!(newer["ok"],true,"{newer}");
                retained_owner = newer["state"]["profiles"]["profileSession"]["owner"].clone();
            }
            release_tx.send(()).unwrap();
            let result = apply.join().unwrap();
            assert_eq!(result["ok"],false,"{result}");
            let status = request(&manager,"profile_status",None,json!({}));
            assert_eq!(status["state"]["profiles"]["profileSession"]["owner"],retained_owner);
            assert_eq!(status["state"]["profiles"]["profileSession"]["state"],"running");
        }
    }
    #[test]
    fn cancellation_between_admission_and_native_prepare_uses_the_captured_epoch() {
        use crate::profile_session::{Host, OwnedRun, RunOwner, APPLY_PHASES};
        let (manager, _) = setup();
        let applied = request(&manager,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}));
        assert_eq!(applied["ok"],true);
        let retained_owner = applied["state"]["profiles"]["profileSession"]["owner"].clone();
        let captured = manager.profile_admission_epoch.load(Ordering::Acquire);
        let (document, assignments, read_only, virtual_slots) = manager.profiles.lock().unwrap().compile_virtual_source(osg_profiles::DEFAULT_PROFILE_ID).unwrap();
        let mut candidate = crate::profile_session::Candidate { virtual_slots, launch_preparation: false,
            document, assignments, read_only, game_id: None, admission_epoch: Some(captured), stage: None,
        };
        candidate.stage = Some((manager.profile_prepare)(&candidate).unwrap());
        let panels = manager.profile_panels.clone();
        let mut host = crate::profile_session_host::NativeProfileHost::new(
            manager.profile_resources.clone(),manager.controllers.clone(),manager.games.clone(),
            manager.companion_host.clone(),panels,
            false,manager.profile_admission_epoch.clone(),
        );
        let owner = RunOwner {
            session:uuid::Uuid::new_v4().to_string(),generation:1,profile_id:candidate.document.id.clone(),
            profile_revision:1,game_id:None,
        };
        // This is the narrow handoff window after Manager validated admission,
        // before Host::prepare installs NativeRun. A late epoch load would miss it.
        manager.profile_admission_epoch.fetch_add(1,Ordering::AcqRel);
        assert!(host.prepare(&candidate,&owner).unwrap_err().contains("cancelled"));
        candidate.admission_epoch = Some(manager.profile_admission_epoch.load(Ordering::Acquire));
        candidate.stage = Some((manager.profile_prepare)(&candidate).unwrap());
        let prepared = host.prepare(&candidate,&owner).unwrap();
        let run = OwnedRun {
            owner:owner.clone(),snapshot:osg_profiles::session::AppliedSnapshot::capture(&candidate.document).unwrap().summary().clone(),
            program_hash:prepared.program_hash.clone(),capture_fingerprint:prepared.capture_fingerprint.clone(),
            receipts:vec![],attempted:vec![],
        };
        manager.profile_admission_epoch.fetch_add(1,Ordering::AcqRel);
        assert!(host.validate_prepared(&prepared,&owner).is_err());
        for phase in APPLY_PHASES {
            assert!(host.enter(phase,&prepared,&run).unwrap_err().contains("cancelled"),"{phase:?}");
        }
        host.restore(&run,false).unwrap();
        // Successful Apply itself advances this epoch. Active health must use
        // actual owner/generation fences, rather than this transition-only fence.
        manager.profile_session.lock().unwrap().poll().unwrap();
        assert_eq!(request(&manager,"profile_status",None,json!({}))["state"]["profiles"]["profileSession"]["owner"],retained_owner);
    }
    #[test]
    fn profile_runtime_requires_saved_revision_and_keeps_navigation_separate() {
        let (manager, _) = setup();
        let default = osg_profiles::DEFAULT_PROFILE_ID;
        let applied = request(&manager,"profile_apply",None,json!({"id":default,"expectedRevision":1}));
        assert_eq!(applied["ok"],true,"{applied}");
        assert_eq!(applied["state"]["profiles"]["session"]["state"],"running");
        let owner=applied["state"]["profiles"]["profileSession"]["owner"].clone();
        let created=request(&manager,"profile_create",None,json!({"name":"Draft only"}));
        let document=&created["state"]["profiles"]["document"];
        assert_eq!(request(&manager,"profile_get",None,json!({"id":document["id"]}))["ok"],true);
        assert_eq!(request(&manager,"profile_select",None,json!({"id":document["id"],"selectionSource":"manual"}))["ok"],true);
        assert_eq!(request(&manager,"profile_status",None,json!({}))["state"]["profiles"]["profileSession"]["owner"],owner);
        assert_eq!(request(&manager,"profile_apply",None,json!({"id":document["id"],"expectedRevision":2}))["ok"],false);
        assert_eq!(request(&manager,"profile_status",None,json!({}))["state"]["profiles"]["profileSession"]["owner"],owner);
        for command in ["module_usb_claim","module_usb_config_apply","module_usb_actions_invoke","action_invoke_owned","config_stage","controller_update","companion_assign","profile_reset"] {
            let blocked=request(&manager,command,None,json!({}));
            assert_eq!(blocked["ok"],false,"{command}");
            assert!(blocked["error"].as_str().unwrap().contains("Deactivate or recover"),"{command}: {blocked}");
        }
        assert_eq!(request(&manager,"controller_list",None,json!({}))["ok"],true);
        assert_eq!(request(&manager,"mapping_status",None,json!({}))["ok"],false);
        assert_eq!(request(&manager,"module_usb_list",None,json!({}))["ok"],true);
        assert_eq!(request(&manager,"profile_stop",None,json!({}))["ok"],true);
    }
    fn learning_manager(gate:Option<Arc<std::sync::Barrier>>)->(GatewayManager,Value){let (manager,_)=setup();let mut manager=Arc::try_unwrap(manager).ok().unwrap();let(runtime,source)=crate::profile_input_learning::manager_fixture(manager.profile_admission_epoch.clone(),gate);manager.profile_learning=Arc::new(runtime);(manager,source)}
    #[test]
    fn mcp_input_learning_and_recovery_reads_share_native_admission() {
        let (manager, mut source) = learning_manager(None);
        let manager = Arc::new(manager);
        let tools = crate::mcp_tools::Tools::new(manager.clone());
        let call = |name, args| tools.call(name, args, "input-learning-mcp");
        source["operationId"] = json!(uuid::Uuid::new_v4());
        let started = call("profile_input_learn_start", source.clone());
        assert_eq!(started["ok"], true, "{started}");
        assert_eq!(call("profile_input_learn_start", source), started);
        let id = &started["data"]["learnId"];
        let status = call("profile_input_learn_status", json!({"learnId":id}));
        assert_eq!(status["data"]["phase"], "listening", "{status}");
        let missing = call("profile_input_learn_status", json!({"learnId":uuid::Uuid::new_v4()}));
        assert_eq!(missing["ok"], false);
        let cancelled = call("profile_input_learn_cancel", json!({"learnId":id,"operationId":uuid::Uuid::new_v4()}));
        assert_eq!(cancelled["data"]["phase"], "stopped", "{cancelled}");
        assert_eq!(call("profile_input_learn_status", json!({"learnId":id}))["data"]["candidates"], json!([]));
        assert_eq!(call("profile_retired_recovery_status", json!({}))["data"]["required"], false);
        assert_eq!(call("controller_visibility_status", json!({"sourceId":"test-source"}))["ok"], true);
        let missing_target = call("controller_visibility_restore", json!({
            "sourceId":"test-source", "expectedActiveOwner":null, "operationId":uuid::Uuid::new_v4()
        }));
        assert_eq!(missing_target["error"]["code"], "invalid_arguments");
        let forged_reference = call("profile_retired_recovery_acknowledge", json!({
            "reference":{"id":{"kind":"companion","file":"../forged"},"owner":{"session":uuid::Uuid::new_v4(),"generation":"1"},"recordHash":format!("sha256:{}", "0".repeat(64))},
            "operationId":uuid::Uuid::new_v4()
        }));
        assert_eq!(forged_reference["error"]["code"], "approval_required");
        let unqualified = call("profile_retired_recovery_provision_recover", json!({
            "reference":{"operation":uuid::Uuid::new_v4(),"recordHash":format!("sha256:{}", "0".repeat(64)),"target":1,"refreshUncertain":false},
            "operationId":uuid::Uuid::new_v4()
        }));
        assert_eq!(unqualified["ok"], false);
        assert!(request(&manager, "profile_status", None, json!({}))["state"]["profiles"]["profileSession"]["owner"].is_null());
        let applied = request(&manager, "profile_apply", None, json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}));
        let owner = &applied["state"]["profiles"]["profileSession"]["owner"];
        assert!(owner.is_object());
        let stale = call("controller_visibility_restore", json!({
            "sourceId":"test-source", "sessionId":uuid::Uuid::new_v4(), "expectedActiveOwner":owner, "operationId":uuid::Uuid::new_v4()
        }));
        assert_eq!(stale["ok"], false);
        assert_eq!(request(&manager, "profile_status", None, json!({}))["state"]["profiles"]["profileSession"]["owner"], *owner);
        request(&manager, "profile_stop", None, json!({}));
    }
    #[test]
    fn input_learning_manager_start_is_strict_passive_and_controls_invalidate_before_effects(){
        let(manager,source)=learning_manager(None);let started=request(&manager,"profile_input_learn_start",None,source.clone());assert_eq!(started["ok"],true,"{started}");let id=started["state"]["profileLearning"]["learnId"].as_str().unwrap();
        for command in ["profile_status","controller_list","profile_list"]{assert_eq!(request(&manager,command,None,json!({}))["ok"],true);assert_eq!(request(&manager,"profile_input_learn_status",None,json!({"learnId":id}))["state"]["profileLearning"]["phase"],"listening");}
        let mut forged=source.clone();for key in ["owner","sample","token","resume"]{forged[key]=json!(true);assert_eq!(request(&manager,"profile_input_learn_start",None,forged.clone())["ok"],false);forged.as_object_mut().unwrap().remove(key);}
        let applied=request(&manager,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}));assert_eq!(applied["ok"],true,"{applied}");let owner=applied["state"]["profiles"]["profileSession"]["owner"].clone();assert_eq!(request(&manager,"profile_input_learn_status",None,json!({"learnId":id}))["state"]["profileLearning"]["phase"],"stopped");
        let denied=request(&manager,"profile_input_learn_start",None,source.clone());assert_eq!(denied["ok"],false);assert_eq!(request(&manager,"profile_status",None,json!({}))["state"]["profiles"]["profileSession"]["owner"],owner);
        request(&manager,"profile_stop",None,json!({}));let newer=request(&manager,"profile_input_learn_start",None,source);assert_eq!(newer["ok"],true,"{newer}");let newer_id=&newer["state"]["profileLearning"]["learnId"];assert_eq!(request(&manager,"profile_input_learn_cancel",None,json!({"learnId":id}))["ok"],false);assert_eq!(request(&manager,"profile_input_learn_status",None,json!({"learnId":newer_id}))["state"]["profileLearning"]["phase"],"listening");request(&manager,"action_invoke",None,json!({}));assert_eq!(request(&manager,"profile_input_learn_status",None,json!({"learnId":newer_id}))["state"]["profileLearning"]["phase"],"stopped");
    }
    #[test]
    fn input_learning_pending_apply_and_late_baseline_cannot_overlap_new_output(){
        let (manager,source)=learning_manager(None);manager.profile_pending.store(1,Ordering::Release);let blocked=request(&manager,"profile_input_learn_start",None,source);assert_eq!(blocked["ok"],false);assert!(blocked["error"].as_str().unwrap().contains("pending profile activation"));manager.profile_pending.store(0,Ordering::Release);
        let gate=Arc::new(std::sync::Barrier::new(2));let(manager,source)=learning_manager(Some(gate.clone()));let manager=Arc::new(manager);let learning=manager.clone();let pending=std::thread::spawn(move||request(&learning,"profile_input_learn_start",None,source));gate.wait();let applied=request(&manager,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}));assert_eq!(applied["ok"],true,"{applied}");gate.wait();let late=pending.join().unwrap();assert_eq!(late["ok"],false,"{late}");assert!(late["error"].as_str().unwrap().contains("cancelled"));assert_eq!(request(&manager,"profile_status",None,json!({}))["state"]["profiles"]["profileSession"]["state"],"running");
    }
    #[test]
    fn input_learning_rejects_existing_endpoint_fallback_work_until_exact_release(){
        let(manager,source)=learning_manager(None);let adapter=Arc::new(MockAdapter::default());manager.sessions.lock().unwrap().insert(FIRST.into(),adapter.clone());
        adapter.endpoint_activity.begin().finish("physical:100","action_claim",None,Some(&json!({"leaseId":7,"remainingMs":5000})));
        let denied=request(&manager,"profile_input_learn_start",None,source.clone());assert_eq!(denied["ok"],false,"{denied}");assert!(denied["error"].as_str().unwrap().contains("output leases"));assert!(adapter.calls.lock().unwrap().is_empty(),"admission must only read cached activity");
        adapter.endpoint_activity.begin().finish("physical:100","action_release",Some(7),Some(&json!({"leaseId":7,"released":true})));
        let started=request(&manager,"profile_input_learn_start",None,source);assert_eq!(started["ok"],true,"{started}");
    }
    #[test]
    fn input_learning_keeps_bounded_fallback_guard_when_bad_handshake_retires_the_adapter(){
        let(manager,source)=learning_manager(None);let adapter=Arc::new(MockAdapter::default());adapter.wrong_identity.store(true,Ordering::Release);adapter.endpoint_activity.begin().finish("physical:100","action_claim",None,Some(&json!({"leaseId":7,"remainingMs":5000})));manager.sessions.lock().unwrap().insert(FIRST.into(),adapter);
        assert_eq!(request(&manager,"connect",Some(FIRST),json!({}))["ok"],false);assert!(manager.sessions.lock().unwrap().is_empty());
        let blocked=request(&manager,"profile_input_learn_start",None,source.clone());assert_eq!(blocked["ok"],false);assert!(blocked["error"].as_str().unwrap().contains("output leases"));
        *manager.retired_output_until.lock().unwrap()=Some(std::time::Instant::now()-std::time::Duration::from_millis(1));assert_eq!(request(&manager,"profile_input_learn_start",None,source)["ok"],true);
    }

    #[test]
    fn applied_port_inspection_rejects_retired_owner_after_editor_save_updates_the_run() {
        use osg_profiles::{Port,Resource,ResourceKind,ProcessingNode,Direction,PortContract,PortValue,Binding,Endpoint};
        let (manager,_) = setup();
        let mut document=osg_profiles::default_document();
        let contract=PortContract::State {schema:osg_profiles::resources_ports::ScalarSchema::Boolean{},freshness_ms:1000,fallback:None};
        document.resources.push(Resource{id:"display".into(),name:"Optional display".into(),kind:ResourceKind::Companion,required:false,ports:vec![Port{id:"indicator".into(),name:"Indicator".into(),direction:Direction::Input,contract:contract.clone()}]});
        document.processing_nodes.push(ProcessingNode{ draft: None,id:"constant".into(),name:"Constant".into(),operation:osg_mapping::program::Operation::Constant{value:PortValue::Boolean(true)},inputs:vec![],outputs:vec![Port{id:"value".into(),name:"Value".into(),direction:Direction::Output,contract}]});
        document.bindings.push(Binding{id:"to-display".into(),from:Endpoint{node_id:"constant".into(),port_id:"value".into()},to:Endpoint{node_id:"display".into(),port_id:"indicator".into()}});
        let saved=request(&manager,"profile_editor_save",None,json!({"document":document,"expectedRevision":1,"assignments":[]}));
        assert_eq!(saved["ok"],true,"{saved}");
        let applied=request(&manager,"profile_apply",None,json!({"id":document.id,"expectedRevision":2}));
        assert_eq!(applied["ok"],true,"{applied}");
        let owner=applied["state"]["profiles"]["profileSession"]["owner"].clone();
        let page=request(&manager,"profile_runtime_inspect",None,json!({"owner":owner}));assert_eq!(page["ok"],true,"{page}");
        let page=&page["state"]["profileInspection"];assert_eq!(page["total"],2);assert_eq!(page["owner"],owner);assert_eq!(page["appliedSnapshot"]["revision"],2);
        assert_eq!(page["ports"][0]["sample"],json!({"status":"known","value":{"kind":"scalar","value":true}}));
        let retained=page["ports"].as_array().unwrap().iter().find(|port|port["endpoint"]==json!({"nodeId":"display","portId":"indicator"})).unwrap().clone();
        let observed_us=retained["observedUs"].as_str().unwrap().parse::<u64>().unwrap();
        assert!(observed_us>0,"Native startup must retain the actual nonzero capture clock: {retained}");
        let mut edited=saved["state"]["profiles"]["document"].clone();edited["processingNodes"][0]["operation"]["value"]=json!(false);
        let saved=request(&manager,"profile_editor_save",None,json!({"document":edited,"expectedRevision":2,"assignments":[]}));
        assert_eq!(saved["ok"],true,"{saved}");
        assert_eq!(saved["state"]["profiles"]["saveApplication"]["state"],"applied");
        let old=request(&manager,"profile_runtime_inspect",None,json!({"owner":owner,"nodeId":"display","limit":1}));assert_eq!(old["ok"],false,"{old}");
        let current=saved["state"]["profiles"]["profileSession"]["owner"].clone();
        let current=request(&manager,"profile_runtime_inspect",None,json!({"owner":current,"nodeId":"display","limit":1}));assert_eq!(current["ok"],true,"{current}");
        assert_eq!(current["state"]["profileInspection"]["appliedSnapshot"]["revision"],3);
        assert_eq!(current["state"]["profileInspection"]["ports"][0]["sample"]["value"]["value"],false);
        for fields in [json!({"owner":owner,"limit":65}),json!({"owner":owner,"nodeId":"missing"}),json!({"owner":owner,"drive":true})] {assert_eq!(request(&manager,"profile_runtime_inspect",None,fields)["ok"],false);}
        let mut wrong=owner.clone();wrong["generation"]=json!(999);assert_eq!(request(&manager,"profile_runtime_inspect",None,json!({"owner":wrong}))["ok"],false);
        assert_eq!(request(&manager,"profile_stop",None,json!({}))["ok"],true);
        assert_eq!(request(&manager,"profile_runtime_inspect",None,json!({"owner":owner}))["ok"],false);
    }

    #[test]
    fn native_profile_acquires_can_inputs_and_disarms_changed_routes_without_output_writes() {
        use crate::stm32_panel_wire::{Edge, Packet, Payload, Record};
        use osg_profiles::{Port,Resource,ResourceKind,ProcessingNode,Direction,Binding,Endpoint};
        const MODULE: &str = "0123456789abcdef0123456789abcdef";
        let(manager,provider)=setup();
        assert_eq!(request(&manager,"connect",Some(FIRST),json!({"port":"COM1"}))["ok"],true);
        let adapter=provider.adapters.lock().unwrap()[0].clone();
        let route=json!([1,5,3,2]);
        {
            let mut state=adapter.state.lock().unwrap();
            state["epoch"]=json!(1);state["canProtocol"]=json!(3);state["panelStreamSupported"]=json!(true);
            state["modules"]=json!([{"id":MODULE,"name":"Panel","online":true,"node":5,"sourceNode":42,"lease":3,"boot":2,"buttonCount":1,"axisCount":0,"neutral":[],"configurationGeneration":4,"canConfigure":true}]);
            state["moduleActions"]=json!({(MODULE):{"status":"unsupported","route":route,"configurationGeneration":4}});
        }
        let send = |sequence, cursor, payload| adapter.panels.accept(Record::Event {
            module_id: MODULE.into(), source_node: 42,
            packet: Packet { node: 5, lease: 3, boot_session: 2, gateway_epoch: 1,
                configuration_generation: 4, sequence, cursor, sampled_at_ms: 10 + sequence, payload },
        }, std::time::Instant::now());
        manager.profile_resources.refresh_native().unwrap();
        let listed=manager.profile_resources.request(&json!({"command":"profile_resources_list","offset":0,"limit":128})).unwrap();
        let resource=listed["resources"].as_array().unwrap().iter().find(|r|r["resourceType"]=="osg-module").expect("actual CAN resource");
        let details=manager.profile_resources.request(&json!({"command":"profile_resources_inspect","resourceId":resource["id"],"offset":0,"limit":128})).unwrap();
        let observed=details["ports"].as_array().unwrap().iter().find(|p|p["descriptor"]["id"]=="button:0").unwrap();
        let contract:osg_profiles::PortContract=serde_json::from_value(observed["descriptor"]["contract"].clone()).unwrap();
        let mut document=osg_profiles::default_document();
        document.resources.push(Resource{id:"panel".into(),name:"Panel".into(),kind:ResourceKind::Device,required:true,ports:vec![Port{id:"pressed".into(),name:"Pressed".into(),direction:Direction::Output,contract:contract.clone()}]});
        document.processing_nodes.push(ProcessingNode{ draft: None,id:"invert".into(),name:"Readout".into(),operation:osg_mapping::program::Operation::Not{},inputs:vec![Port{id:"input".into(),name:"Input".into(),direction:Direction::Input,contract:contract.clone()}],outputs:vec![Port{id:"output".into(),name:"Output".into(),direction:Direction::Output,contract}]});
        document.bindings.push(Binding{id:"to-readout".into(),from:Endpoint{node_id:"panel".into(),port_id:"pressed".into()},to:Endpoint{node_id:"invert".into(),port_id:"input".into()}});
        let assignments=json!([{"resourceId":"panel","sourceId":resource["id"],"ports":[{"profilePortId":"pressed","observedPortId":"button:0","expectedContractHash":observed["contractHash"]}]}]);
        assert_eq!(request(&manager,"profile_editor_save",None,json!({"document":document,"expectedRevision":1,"assignments":assignments}))["ok"],true);
        send(1, 0, Payload::Layout { contact_count: 1, encoder_count: 0, selector_count: 0, maintained: [0; 16] });
        send(2, 0, Payload::State { held: [0; 16], axes: [0; 8], axis_available: 0 });
        let topic = format!("can.inputs.{}.{MODULE}", FIRST.trim_start_matches("stm32:"));
        let inspect = |topic: &str| manager.mcp_request(json!({"command":"can_input_inspect","topic":topic}));
        assert_eq!(inspect(&topic)["state"]["canInput"]["held"], json!([false]));
        assert_eq!(inspect("can.inputs.invalid")["ok"], false);
        let applied=request(&manager,"profile_apply",None,json!({"id":document.id,"expectedRevision":2}));assert_eq!(applied["ok"],true,"{applied}");
        let owner=applied["state"]["profiles"]["profileSession"]["owner"].clone();
        send(3, 1, Payload::Edges(vec![Edge { control: 0, pressed: true, captured_at_ms: 13 }]));
        let deadline=std::time::Instant::now()+Duration::from_secs(2);
        loop {
            manager.profile_session.lock().unwrap().poll().unwrap();
            let inspected=request(&manager,"profile_runtime_inspect",None,json!({"owner":owner,"nodeId":"panel"}));assert_eq!(inspected["ok"],true,"{inspected}");
            if inspected["state"]["profileInspection"]["ports"][0]["sample"]["value"]["value"]==true {break;}
            assert!(std::time::Instant::now()<deadline,"{inspected}");std::thread::sleep(Duration::from_millis(10));
        }
        adapter.state.lock().unwrap()["modules"][0]["boot"]=json!(99);
        adapter.panels.accept(Record::Loss { module_id: MODULE.into() }, std::time::Instant::now());
        assert_eq!(inspect(&topic)["state"]["canInput"]["status"], "unavailable");
        let deadline=std::time::Instant::now()+Duration::from_secs(2);
        loop {
            manager.profile_session.lock().unwrap().poll().unwrap();
            let status=request(&manager,"profile_status",None,json!({}));
            if status["state"]["profiles"]["profileSession"]["state"]=="degraded" {break;}
            assert!(std::time::Instant::now()<deadline,"{status}");std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(request(&manager,"profile_stop",None,json!({}))["ok"],true);
        assert!(adapter.calls.lock().unwrap().iter().all(|r|r["command"] == "connect"));
    }

    #[test]
    fn profile_stop_releases_owner_and_removed_pause_is_rejected() {
        let (manager, _) = setup();
        let fields=json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1});
        assert_eq!(request(&manager,"profile_apply",None,fields.clone())["ok"],true);
        let owner = manager.profile_session.lock().unwrap().status().owner.clone();
        for paused in [true, false] {
            assert_eq!(request(&manager,"profile_pause",None,json!({"paused":paused}))["ok"],false);
            assert_eq!(manager.profile_session.lock().unwrap().status().owner,owner);
        }
        assert_eq!(request(&manager,"profile_stop",None,json!({}))["ok"],true);
        let status=request(&manager,"profile_status",None,json!({}));
        assert_eq!(status["state"]["profiles"]["session"]["state"],"stopped");
        assert!(status["state"]["profiles"]["profileSession"]["owner"].is_null());
        assert!(status["state"]["profiles"]["profileSession"].get("paused").is_none());
        assert!(status["state"]["profiles"]["session"].get("paused").is_none());
        assert_eq!(request(&manager,"profile_apply",None,fields)["ok"],true);
    }

    #[test]
    fn profile_runtime_rejects_forged_authority_and_replay_flags() {
        let (manager, _) = setup();
        for (command,fields) in [
            ("profile_apply",json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1,"owner":{"generation":5}})),
            ("profile_apply",json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1,"gameId":"dcs","processIdentity":{"pid":1}})),
            ("profile_game_launch",json!({"gameId":"dcs","profileId":osg_profiles::DEFAULT_PROFILE_ID})),
            ("profile_game_launch",json!({"gameId":"dcs","processIdentity":{"pid":1}})),
            ("profile_game_launch",json!({"gameId":"unknown"})),
            ("profile_game_launch",json!({})),
            ("profile_stop",json!({"replay":true})),
            ("profile_recover",json!({"rehide":true})),
            ("profile_pause",json!({"paused":"false"})),
        ] {assert_eq!(request(&manager,command,None,fields)["ok"],false,"{command}");}
        assert!(request(&manager,"profile_status",None,json!({}))["state"]["profiles"]["profileSession"]["owner"].is_null());
    }

    #[test]
    fn profile_request_budget_does_not_expand_gateway_command_budget() {
        let (manager, _) = setup();
        let oversized_legacy = request(&manager, "status", None, json!({"payload":"x".repeat(70_000)}));
        assert_eq!(oversized_legacy["error"], "Invalid gateway request.");
        let profile = request(&manager, "profile_apply", None, json!({"payload":"x".repeat(70_000)}));
        assert_eq!(profile["ok"], false);
        assert_ne!(profile["error"], "Invalid gateway request.");
        let oversized_profile = request(&manager, "profile_import", None, json!({"payload":"x".repeat(PROFILE_REQUEST_LIMIT)}));
        assert_eq!(oversized_profile["error"], "Invalid gateway request.");
    }
    include!("../../tests/fixtures/profiles/editor-boundary.rs");
    #[test]
    fn atomic_editor_save_accepts_legal_combined_payload_without_device_discovery() {
        let (manager, provider) = setup();
        let mut payload = editor_boundary_request();
        payload["clientId"] = json!(CLIENT);
        manager.profile_resources.retain_fixture_assignments(&mut payload);
        assert!(payload.to_string().len() > PROFILE_REQUEST_LIMIT);
        assert!(payload.to_string().len() < PROFILE_EDITOR_REQUEST_LIMIT);
        let result = manager.request(payload.clone());
        assert_eq!(result["ok"], true, "{}", result["error"]);
        assert_eq!(result["state"]["profiles"]["assignments"].as_array().unwrap().len(), 16);
        assert_eq!(result["state"]["profiles"]["document"]["revision"], 1);
        assert!(provider.adapters.lock().unwrap().is_empty());
        payload["command"] = json!("profile_import");
        assert_eq!(manager.request(payload)["error"], "Invalid gateway request.");
        assert_eq!(request(&manager, "profile_editor_save", None, json!({"payload":"x".repeat(PROFILE_EDITOR_REQUEST_LIMIT)}))["error"], "Invalid gateway request.");
    }
    #[test]
    fn graph_compilation_and_paged_inspection_never_select_save_or_open_a_device() {
        let (manager, provider) = setup();
        let created = request(&manager, "profile_create", None, json!({"name":"Flight"}));
        let mut document = created["state"]["profiles"]["document"].clone();
        document["name"] = json!("Unsaved draft name");
        let compiled = request(&manager, "profile_compile", None, json!({"document":document}));
        assert_eq!(compiled["ok"], true, "{compiled}");
        let preview = &compiled["state"]["profileCompilation"];
        assert_eq!(preview["profileId"], document["id"]);
        assert_eq!(preview["profileRevision"], 1);
        let inspected = request(&manager, "profile_compilation_inspect", None,
            json!({"compilationId":preview["compilationId"],"section":"sources","offset":0,"limit":32}));
        assert_eq!(inspected["ok"], true);
        assert_eq!(inspected["state"]["profileCompilation"]["items"], json!([]));
        let saved = request(&manager, "profile_get", None, json!({"id":document["id"]}));
        assert_eq!(saved["state"]["profiles"]["document"]["name"], "Flight");
        let mut invalid_draft = document.clone();
        invalid_draft["bindings"] = json!([{"id":"missing-binding","from":{"nodeId":"missing-source","portId":"value"},"to":{"nodeId":"missing-sink","portId":"value"}}]);
        let invalid_preview = request(&manager, "profile_compile", None, json!({"document":invalid_draft}));
        assert_eq!(invalid_preview["ok"], true, "{invalid_preview}");
        assert_eq!(invalid_preview["state"]["profileCompilation"]["readiness"], "invalid");
        assert!(invalid_preview["state"]["profileCompilation"]["programHash"].is_null());
        let renamed = request(&manager, "profile_rename", None, json!({"id":document["id"],"expectedRevision":1,"name":"Saved name"}));
        assert_eq!(renamed["ok"], true);
        let stale = request(&manager, "profile_compile", None, json!({"document":document}));
        assert_eq!(stale["ok"], false);
        assert!(stale["error"].as_str().unwrap().contains("revision changed"));
        // An old preview remains an explicit capture of its old revision.
        let old = request(&manager, "profile_compilation_inspect", None,
            json!({"compilationId":preview["compilationId"],"section":"order"}));
        assert_eq!(old["state"]["profileCompilation"]["profileRevision"], 1);
        let assignments = request(&manager, "profile_assignments_get", None, json!({"id":document["id"]}));
        assert_eq!(assignments["state"]["profiles"]["assignments"], json!([]));
        let assigned = request(&manager, "profile_assignments_save", None,
            json!({"id":document["id"],"expectedRevision":2,"assignments":[]}));
        assert_eq!(assigned["ok"], true, "{assigned}");
        assert_eq!(assigned["state"]["profiles"]["document"]["revision"], 3);
        let status = request(&manager, "profile_status", None, json!({}));
        assert_eq!(status["state"]["profiles"]["session"]["selectedProfileId"], osg_profiles::DEFAULT_PROFILE_ID);
        assert_eq!(status["state"]["profiles"]["session"]["state"], "stopped");
        let draft = osg_profiles::new_document("Unsaved preview").unwrap();
        let draft_preview = request(&manager,"profile_compile",None,json!({"document":draft,"assignments":[]}));
        assert_eq!(draft_preview["ok"],true,"{draft_preview}");
        assert_eq!(draft_preview["state"]["profileCompilation"]["profileId"],draft.id);
        assert_eq!(request(&manager,"profile_get",None,json!({"id":draft.id}))["ok"],false);
        let rejected_pins = request(&manager,"profile_compile",None,json!({"document":draft,"assignments":[{"resourceId":"unknown","sourceId":"device","ports":[]}]}));
        assert_eq!(rejected_pins["ok"],false);
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert!(manager.sessions.lock().unwrap().is_empty());
        assert!(manager.companion_host.resource_transport("missing").is_none());
        manager.shutdown();
        assert_eq!(request(&manager, "profile_compile", None, json!({"document":document}))["ok"], false);
    }
    #[test]
    fn compiler_authority_can_only_come_from_the_native_capture() {
        let (manager, provider) = setup();
        for extra in [json!({"snapshot":{}}), json!({"backend":{"available":true,"qualified":true}}),
            json!({"resourceTokens":[]}), json!({"gameContext":{"gameId":"dcs"}})] {
            let mut fields = json!({"document":osg_profiles::default_document()});
            for (key, value) in extra.as_object().unwrap() { fields[key] = value.clone(); }
            let rejected = request(&manager, "profile_compile", None, fields);
            assert_eq!(rejected["ok"], false);
            assert!(rejected["error"].as_str().unwrap().contains("Unknown compiler request field"));
        }
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert!(manager.sessions.lock().unwrap().is_empty());
    }
    #[test]
    fn system_inventory_is_read_only_and_does_not_enter_profile_or_game_admission() {
        let (manager, provider) = setup();
        let admission = manager.profile_admission.write().unwrap();
        let game_admission = manager.game_admission.write().unwrap();
        let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
        let response = request(&manager, "system_inventory", None, json!({}));
        assert_eq!(response["ok"], true);
        assert_eq!(response["state"]["systemInventory"]["virtualDevices"], json!([]));
        assert_eq!(response["state"]["systemInventory"]["hiddenDevices"], json!([]));
        assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire),epoch);
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert_eq!(request(&manager, "system_inventory", None, json!({"write":true}))["ok"], false);
        assert_eq!(manager.request(json!({"command":"system_inventory"}))["ok"], false);
        drop(game_admission);
        drop(admission);
        manager.shutdown();
        assert_eq!(request(&manager, "system_inventory", None, json!({}))["ok"], false);
    }
    #[test]
    fn game_telemetry_inspection_bypasses_admission_and_never_changes_native_control_epoch() {
        let (manager,provider)=setup();
        manager.games.seed_test_catalogue(vec![json!({
            "id":"assetto-corsa-evo",
            "name":"Assetto Corsa EVO",
            "provider":"assetto-corsa",
            "integrationKey":"assetto-corsa-evo",
            "integrationCompatible":true,
            "installed":true,
            "launchSupported":false,
            "processMonitoringSupported":true
        })]);
        let profile=manager.profile_admission.write().unwrap();
        let game=manager.game_admission.write().unwrap();
        let epoch=manager.profile_admission_epoch.load(Ordering::Acquire);
        let response=request(&manager,"game_telemetry_inspect",None,json!({"gameId":"assetto-corsa-evo","search":"engine.rpm","limit":8}));
        assert_eq!(response["ok"],true,"{response}");
        assert_eq!(response["state"]["gameTelemetry"]["games"].as_array().unwrap().len(),1);
        let observation = manager.observations.subscribe("telemetry-test", "ui", "games.telemetry", |_| Ok(())).unwrap();
        let selected = json!({"gameId":"assetto-corsa-evo","observationId":observation});
        assert_eq!(request(&manager,"game_telemetry_inspect",None,selected.clone())["ok"],true);
        manager.observations.unsubscribe("telemetry-test", &observation).unwrap();
        let closed = request(&manager,"game_telemetry_inspect",None,selected);
        assert_eq!(closed["ok"],false);
        assert!(closed["error"].as_str().unwrap().contains("observation has closed"));
        assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire),epoch);
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert_eq!(manager.request(json!({"command":"game_telemetry_inspect"}))["ok"],false);
        drop(game);drop(profile);manager.shutdown();
    }
    #[test]
    fn controller_status_is_independent_of_gateway_inventory_and_rejects_invalid_edits() {
        let (manager, provider) = setup();
        let response = request(&manager, "controller_list", None, json!({}));
        assert_eq!(response["ok"], true);
        assert_eq!(
            response["state"]["controllers"]["backendStatus"],
            "unavailable"
        );
        assert_eq!(response["state"]["controllers"]["total"], 0);
        assert!(provider.adapters.lock().unwrap().is_empty());
        let bad = request(
            &manager,
            "controller_inspect",
            None,
            json!({"sourceId":"missing"}),
        );
        assert_eq!(bad["ok"], false);
        assert!(bad["error"]
            .as_str()
            .unwrap()
            .contains("Unknown controller"));
        manager.shutdown();
        assert_eq!(
            request(&manager, "controller_list", None, json!({}))["ok"],
            false
        );
    }
    #[test]
    fn discovery_is_complete_deduplicated_and_never_opens_or_disconnects() {
        let (manager, provider) = setup();
        let mut aliases = provider.ports.lock().unwrap();
        aliases.push(port(FIRST, "/dev/tty.usbmodem123"));
        aliases.push(port(FIRST, "/dev/cu.usbmodem123"));
        let mut unknown = port(FIRST, "COM4");
        unknown.manufacturer = Some("Unrelated".into());
        aliases.push(unknown);
        drop(aliases);
        let result = request(&manager, "ports", None, json!({}));
        assert_eq!(result["state"]["ports"].as_array().unwrap().len(), 4);
        assert_eq!(result["state"]["connected"], false);
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert_eq!(
            request(&manager, "connect", Some(FIRST), json!({"port":"COM1"}))["ok"],
            true
        );
        request(&manager, "ports", None, json!({}));
        assert_eq!(
            request(&manager, "status", Some(FIRST), json!({}))["state"]["connected"],
            true
        );
        assert_eq!(provider.adapters.lock().unwrap().len(), 1);
    }
    #[test]
    fn same_backend_and_cross_backend_sessions_keep_state_and_ownership_separate() {
        const SHARED_MODULE: &str = "00112233445566778899aabbccddeeff";
        let (manager, provider) = setup();
        for id in [FIRST, SECOND, PICO] {
            assert_eq!(
                request(&manager, "connect", Some(id), json!({}))["ok"],
                true
            );
        }
        for (index, id) in [FIRST, SECOND, PICO].iter().enumerate() {
            request(
                &manager,
                "claim",
                Some(id),
                json!({"moduleId":SHARED_MODULE}),
            );
            request(
                &manager,
                "config_stage",
                Some(id),
                json!({"moduleId":SHARED_MODULE,"config":{"name":format!("Gateway {index}")}}),
            );
        }
        for (index, id) in [FIRST, SECOND, PICO].iter().enumerate() {
            let state = request(&manager, "status", Some(id), json!({}))["state"].clone();
            assert_eq!(state["connected"], true);
            assert_eq!(state["gatewayId"], *id);
            assert_eq!(
                state["moduleConfigs"][SHARED_MODULE]["name"],
                format!("Gateway {index}")
            );
            assert_eq!(state["claimedModules"], json!([SHARED_MODULE]));
            assert_eq!(state["ports"].as_array().unwrap().len(), 3);
        }
        request(&manager, "disconnect", Some(SECOND), json!({}));
        assert_eq!(
            request(&manager, "status", Some(FIRST), json!({}))["state"]["connected"],
            true
        );
        assert_eq!(
            request(&manager, "status", Some(PICO), json!({}))["state"]["connected"],
            true
        );
        manager.shutdown();
        assert!(provider
            .adapters
            .lock()
            .unwrap()
            .iter()
            .all(|a| a.closed.load(Ordering::Acquire)));
        assert_eq!(
            request(&manager, "status", Some(FIRST), json!({}))["ok"],
            false
        );
    }
    #[test]
    fn ambiguous_unknown_and_mismatched_targets_never_reach_an_adapter() {
        let (manager, provider) = setup();
        assert_eq!(
            request(&manager, "connect", Some(FIRST), json!({"port":"COM2"}))["ok"],
            false
        );
        assert_eq!(
            request(&manager, "connect", Some(FIRST), json!({"backend":"pico"}))["ok"],
            false
        );
        assert_eq!(
            request(&manager, "status", Some(FIRST), json!({}))["ok"],
            false
        );
        assert!(provider.adapters.lock().unwrap().is_empty());
        request(&manager, "connect", None, json!({"port":"COM1"}));
        assert_eq!(
            request(&manager, "status", None, json!({}))["state"]["gatewayId"],
            FIRST
        );
        request(&manager, "connect", Some(SECOND), json!({}));
        let count: usize = provider
            .adapters
            .lock()
            .unwrap()
            .iter()
            .map(|a| a.calls.lock().unwrap().len())
            .sum();
        for command in ["status", "disconnect", "claim", "config_stage"] {
            assert_eq!(request(&manager, command, None, json!({}))["ok"], false);
        }
        assert_eq!(
            provider
                .adapters
                .lock()
                .unwrap()
                .iter()
                .map(|a| a.calls.lock().unwrap().len())
                .sum::<usize>(),
            count
        );
    }
    fn configuration_setup() -> (Arc<GatewayManager>, Arc<MockProvider>, Value) {
        let (mut manager,provider) = setup();
        let state = Arc::get_mut(&mut manager).unwrap();
        state.module_usb = Arc::new(crate::module_usb_fleet::tests::manager_fixture());
        state.profile_panels = Arc::new(ProfilePanelIo::new(state.sessions.clone(),state.module_usb.clone(),state.configuration_gate.clone(),Arc::new(AtomicBool::new(false))));
        assert_eq!(request(&manager,"connect",Some(FIRST),json!({}))["ok"],true);
        let module = manager.module_usb.snapshots()[0].value();
        provider.adapters.lock().unwrap()[0].state.lock().unwrap()["modules"] = json!([{"id":module["snapshot"]["identity"]["moduleId"],"online":true,"boot":10}]);
        (manager,provider,module)
    }
    #[test]
    fn configuration_writers_require_explicit_release_before_either_transport_transfer() {
        let (manager,provider,usb) = configuration_setup();
        let module = usb["snapshot"]["identity"]["moduleId"].clone();
        let fields = json!({"key":usb["key"],"route":usb["snapshot"]["route"]});
        assert_eq!(request(&manager,"claim",Some(FIRST),json!({"moduleId":module}))["ok"],true);
        // The private adapter pin is authoritative even when a public response
        // intentionally omits caller-specific claimedModules.
        provider.adapters.lock().unwrap()[0].state.lock().unwrap()["claimedModules"] = json!([]);
        let blocked = request(&manager,"module_usb_claim",None,fields.clone());
        assert_eq!(blocked["ok"],false,"{blocked}");
        assert!(blocked["error"].as_str().unwrap().contains("release the current CAN"));
        assert!(manager.module_usb.snapshots()[0].snapshot.claimed_by.is_none());
        assert_eq!(request(&manager,"claim",Some(FIRST),json!({"moduleId":module}))["ok"],true,"current CAN owner may renew");
        assert_eq!(request(&manager,"release",Some(FIRST),json!({"moduleId":module}))["ok"],true);
        assert_eq!(request(&manager,"module_usb_claim",None,fields.clone())["ok"],true);
        assert_eq!(manager.module_usb.configuration_claims().len(),1);
        let before = provider.adapters.lock().unwrap()[0].calls.lock().unwrap().len();
        let blocked = request(&manager,"claim",Some(FIRST),json!({"moduleId":module,"_directUsbPreferred":false}));
        assert_eq!(blocked["ok"],false,"{blocked}");
        assert!(blocked["error"].as_str().unwrap().contains("release the current Direct USB"));
        assert_eq!(provider.adapters.lock().unwrap()[0].calls.lock().unwrap().len(),before,"opposite claim never reached the worker");
        assert_eq!(request(&manager,"module_usb_claim",None,fields.clone())["ok"],true,"current USB owner may renew");
        assert_eq!(request(&manager,"module_usb_release",None,fields)["ok"],true);
        assert!(manager.module_usb.configuration_claims().is_empty());
        assert_eq!(request(&manager,"claim",Some(FIRST),json!({"moduleId":module}))["ok"],true);
    }
    #[test]
    fn simultaneous_same_client_configuration_claims_choose_only_one_transport() {
        let (manager,_,usb) = configuration_setup();
        let start = Arc::new(std::sync::Barrier::new(3));
        let can_manager = manager.clone();
        let can_start = start.clone();
        let module = usb["snapshot"]["identity"]["moduleId"].clone();
        let can = std::thread::spawn(move || { can_start.wait(); request(&can_manager,"claim",Some(FIRST),json!({"moduleId":module})) });
        let usb_manager = manager.clone();
        let usb_start = start.clone();
        let direct = std::thread::spawn(move || { usb_start.wait(); request(&usb_manager,"module_usb_claim",None,json!({"key":usb["key"],"route":usb["snapshot"]["route"]})) });
        start.wait();
        let can = can.join().unwrap();
        let direct = direct.join().unwrap();
        assert_ne!(can["ok"],direct["ok"],"exactly one same-client transport may acquire a writer: CAN={can} USB={direct}");
        assert_eq!(manager.configuration_claims().len()+manager.module_usb.configuration_claims().len(),1);
    }
    #[test]
    fn native_profile_and_browser_claims_use_the_same_configuration_gate() {
        let (manager,_,usb) = configuration_setup();
        let start = Arc::new(std::sync::Barrier::new(3));
        let native = manager.profile_panels.clone();
        let native_start = start.clone();
        let route = serde_json::from_value(usb["snapshot"]["route"].clone()).unwrap();
        let key = usb["key"].as_str().unwrap().to_owned();
        let direct = std::thread::spawn(move || { native_start.wait(); native.usb(&key,crate::module_usb::UsbRequest::Claim {route,client_id:CLIENT.into()}).is_ok() });
        let browser = manager.clone();
        let browser_start = start.clone();
        let module = usb["snapshot"]["identity"]["moduleId"].clone();
        let can = std::thread::spawn(move || { browser_start.wait(); request(&browser,"claim",Some(FIRST),json!({"moduleId":module}))["ok"]==true });
        start.wait();
        assert_ne!(can.join().unwrap(),direct.join().unwrap());
        assert_eq!(manager.configuration_claims().len()+manager.module_usb.configuration_claims().len(),1);
    }
    #[test]
    fn manager_shutdown_closes_native_panel_io_after_owned_cleanup_phase() {
        let (manager,_,usb) = configuration_setup();
        manager.closed.store(true,Ordering::Release);
        // Public admission closes first, but private coordinator cleanup still
        // needs current route reads and lease/configuration releases.
        assert_eq!(manager.profile_panels.can(json!({"command":"status","gatewayId":FIRST}))["ok"],true);
        manager.shutdown();
        assert_eq!(manager.profile_panels.can(json!({"command":"status","gatewayId":FIRST}))["ok"],false);
        assert!(manager.profile_panels.usb(usb["key"].as_str().unwrap(),crate::module_usb::UsbRequest::ConfigRead{route:serde_json::from_value(usb["snapshot"]["route"].clone()).unwrap()}).is_err());
    }
    #[test]
    fn failed_handshake_and_command_do_not_close_other_gateways() {
        let (manager, provider) = setup();
        request(&manager, "connect", Some(FIRST), json!({}));
        provider.wrong_identity.store(true, Ordering::Release);
        assert_eq!(
            request(&manager, "connect", Some(SECOND), json!({}))["ok"],
            false
        );
        let adapters = provider.adapters.lock().unwrap();
        assert!(!adapters[0].closed.load(Ordering::Acquire));
        assert!(adapters[1].closed.load(Ordering::Acquire));
        drop(adapters);
        assert_eq!(
            request(&manager, "fail", Some(FIRST), json!({}))["ok"],
            false
        );
        assert_eq!(
            request(&manager, "status", Some(FIRST), json!({}))["state"]["connected"],
            true
        );
    }
    #[test]
    fn a_slow_gateway_does_not_hold_the_fleet_lock_and_shutdown_interrupts_all() {
        let (manager, provider) = setup();
        request(&manager, "connect", Some(FIRST), json!({}));
        request(&manager, "connect", Some(SECOND), json!({}));
        let first = provider.adapters.lock().unwrap()[0].clone();
        first.blocked.store(true, Ordering::Release);
        let worker_manager = manager.clone();
        let slow =
            std::thread::spawn(move || request(&worker_manager, "wait", Some(FIRST), json!({})));
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !first.entered.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(first.entered.load(Ordering::Acquire));
        let (sender, receiver) = mpsc::channel();
        let worker_manager = manager.clone();
        std::thread::spawn(move || {
            sender
                .send(request(&worker_manager, "status", Some(SECOND), json!({})))
                .unwrap();
        });
        assert_eq!(
            receiver.recv_timeout(Duration::from_millis(250)).unwrap()["ok"],
            true
        );
        manager.shutdown();
        slow.join().unwrap();
    }

    #[test]
    fn retired_mapping_and_feedback_commands_have_no_authoring_start_or_worker_dispatch() {
        let (manager, provider) = setup();
        for command in ["mapping_profiles","mapping_get","mapping_save","mapping_import_begin","mapping_import_chunk","mapping_import_commit","mapping_export","mapping_assignments_save","mapping_preview_start","mapping_virtual_start","mapping_stop","mapping_status","mapping_panel_sources","mapping_companion_sources","mapping_companion_route","mapping_provision","companion_feedback_routes"] {
            let reply=request(&manager,command,None,json!({"path":"obsolete","profileId":"obsolete","capture":{"resume":true},"companion":{"action":"start"}}));
            assert_eq!(reply["ok"],false,"{command}: {reply}");
            assert!(reply["error"].as_str().unwrap().contains("retired"),"{command}: {reply}");
        }
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert!(manager.sessions.lock().unwrap().is_empty());
        assert_eq!(request(&manager,"profile_list",None,json!({}))["ok"],true);
        assert_eq!(request(&manager,"profile_retired_recovery_status",None,json!({}))["ok"],true);
    }
    #[test]
    fn retained_ownership_blocks_apply_learning_and_ambiguous_cleanup_without_loading_old_configuration() {
        let (manager, provider) = setup();
        let mut manager=Arc::try_unwrap(manager).ok().unwrap();
        let root=crate::test_directory();
        osg_persistence::test_support::write_evidence(&root.path().join("output-recovery.json"),"recovery-output",Some(b"malformed retained owner")).unwrap();
        std::fs::write(root.path().join("local-settings.json"),b"obsolete config").unwrap();
        manager.retired_recovery=Arc::new(crate::profile_retired_recovery::Recovery::new(Some(root.path().into()),false));
        let manager = Arc::new(manager);
        let mcp = crate::mcp_tools::Tools::new(manager.clone());
        let status=request(&manager,"profile_retired_recovery_status",None,json!({}));
        assert_eq!(status["state"]["retiredRecovery"]["required"],true);
        assert_eq!(mcp.call("profile_retired_recovery_status", json!({}), "retained-recovery-fixture")["data"],
            status["state"]["retiredRecovery"]);
        let reply=request(&manager,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}));
        assert_eq!(reply["ok"],false);assert!(reply["error"].as_str().unwrap().contains("retained"));
        let remote = mcp.call("profile_apply", json!({"id":osg_profiles::DEFAULT_PROFILE_ID,
            "expectedRevision":1,"expectedActiveOwner":null,"operationId":uuid::Uuid::new_v4()}), "retained-recovery-fixture");
        assert_eq!(remote["ok"], false, "{remote}");
        assert_eq!(remote["error"]["message"], reply["error"]);
        assert!(manager.guard_learning().unwrap_err().contains("retained"));
        assert_eq!(request(&manager,"profile_retired_recovery_acknowledge",None,json!({"reference":null}))["ok"],false);
        assert_eq!(osg_persistence::test_support::read_evidence(&root.path().join("output-recovery.json"),"recovery-output").unwrap(),b"malformed retained owner");
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert!(manager.profile_session.lock().unwrap().status().owner.is_none());
    }
    #[test]
    fn retained_ownership_appearing_during_slow_preparation_blocks_transition_without_driver_calls() {
        let (mut manager,provider)=setup();
        let root=crate::test_directory();
        Arc::get_mut(&mut manager).unwrap().retired_recovery=Arc::new(crate::profile_retired_recovery::Recovery::new(Some(root.path().canonicalize().unwrap()),false));
        let prepare=manager.profile_prepare.clone();
        let gate=Arc::new(std::sync::Barrier::new(2));let blocked=gate.clone();
        let (entered,saw_entered)=mpsc::sync_channel(0);
        Arc::get_mut(&mut manager).unwrap().profile_prepare=Arc::new(move|candidate|{
            let stage=prepare(candidate)?;entered.send(()).unwrap();blocked.wait();Ok(stage)
        });
        let applying=manager.clone();
        let pending=std::thread::spawn(move||request(&applying,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1})));
        saw_entered.recv_timeout(Duration::from_secs(2)).unwrap();
        let admission=manager.profile_admission.write().unwrap();
        gate.wait();
        let path=root.path().join("output-recovery.json");
        osg_persistence::test_support::write_evidence(&path,"recovery-output",Some(b"interrupted legacy owner")).unwrap();
        drop(admission);
        let reply=pending.join().unwrap();assert_eq!(reply["ok"],false,"{reply}");
        assert!(reply["error"].as_str().unwrap().contains("retained"));
        assert!(manager.profile_session.lock().unwrap().status().owner.is_none());
        assert!(provider.adapters.lock().unwrap().is_empty());
        assert_eq!(osg_persistence::test_support::read_evidence(&path,"recovery-output").unwrap(),b"interrupted legacy owner");
    }
    #[test]
    fn retired_provider_commands_cannot_cancel_or_reconfigure_a_unified_run() {
        let (manager, provider) = setup();
        assert_eq!(request(&manager,"profile_apply",None,json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}))["ok"],true);
        let before = request(&manager,"profile_status",None,json!({}));
        let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
        for command in ["dcs_status","dcs_catalogue","dcs_configure","dcs_start","dcs_stop","integration_get_state","integration_catalogue","integration_save","integration_start","integration_stop","integration_simulate","mapping_stop","game_profile_save","game_activate","game_launch","game_deactivate","companion_feedback_routes","companion_game_capture","controller_visibility_apply","controller_visibility_launch"] {
            let reply=request(&manager,command,None,json!({"contextSession":"forged","profileOwner":{"session":"browser"},"processIdentity":{"pid":1,"epoch":1,"path":"DCS.exe"}}));
            assert_eq!(reply["ok"],false,"{command}: {reply}");
            assert!(reply["error"].as_str().unwrap().contains("retired"),"{reply}");
            assert!(reply["state"].get("dcsBios").is_none());
            assert!(reply["state"].get("integration").is_none());
        }
        assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire),epoch);
        assert_eq!(request(&manager,"profile_status",None,json!({}))["state"]["profiles"]["profileSession"],before["state"]["profiles"]["profileSession"]);
        assert!(provider.adapters.lock().unwrap().is_empty());
        manager.shutdown();
    }

    #[test]
    fn shutdown_during_discovery_cannot_create_a_late_adapter() {
        struct SuspendedDiscovery {
            inner: Arc<MockProvider>,
            entered: AtomicBool,
            released: AtomicBool,
        }
        impl Provider for SuspendedDiscovery {
            fn ports(&self) -> Result<Vec<PortInfo>, String> {
                self.entered.store(true, Ordering::Release);
                while !self.released.load(Ordering::Acquire) {
                    std::thread::sleep(Duration::from_millis(1));
                }
                self.inner.ports()
            }
            fn adapter(&self, backend: &str) -> Arc<dyn Adapter> {
                self.inner.adapter(backend)
            }
        }
        let (_, inner) = setup();
        let provider = Arc::new(SuspendedDiscovery {
            inner: inner.clone(),
            entered: AtomicBool::new(false),
            released: AtomicBool::new(false),
        });
        let manager = Arc::new(GatewayManager::with_provider(provider.clone()));
        let worker_manager = manager.clone();
        let pending =
            std::thread::spawn(move || request(&worker_manager, "connect", Some(FIRST), json!({})));
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while !provider.entered.load(Ordering::Acquire) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(provider.entered.load(Ordering::Acquire));
        manager.shutdown();
        provider.released.store(true, Ordering::Release);
        assert_eq!(pending.join().unwrap()["ok"], false);
        assert!(inner.adapters.lock().unwrap().is_empty());
    }
}

#[cfg(test)]
#[path="profile_debug_controller_gateway_tests.rs"]
mod debug_controller_tests;

#[cfg(test)]
#[path="profile_read_model_gateway_tests.rs"]
mod read_model_tests;

#[cfg(test)]
#[path="gateways/game_cache_tests.rs"]
mod game_cache_tests;

#[cfg(test)]
#[path = "../../tests/e2e/dcs-module-fixture.rs"]
mod dcs_module_fixture;

#[cfg(test)]
mod backup_cancel_adapter_tests;
