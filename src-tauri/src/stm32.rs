//! Physical CAN gateway adapter. CDC observes and changes its registry; HID does
//! not depend on this service, and closing Cockpit must not stop physical inputs.
use crate::transport::{allowed_path, Connection, Factory, NativeFactory, PortInfo};
use crate::transport::notifications::recovery::RecoverySource;
use crate::stm32_panel_capture::{Capture as PanelCapture, Hub as PanelHub};
use crate::stm32_panel_serial::GatewaySerial;
use osg_streams::NativeWake;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    io,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const CLOSED: &str = "Cockpit physical gateway service has closed.";
const NO_CONNECTION: &str = "Connect the OpenSimGear CAN gateway first.";
const FRAME_LIMIT: usize = 65_536;
const MODULE_LIMIT: usize = 10; // Legacy CDC v2.
const AUTOMATIC_MODULE_LIMIT: usize = 32;
const INVALID: &str =
    "Unsupported or malformed OpenSimGear CAN gateway snapshot (protocol 2 or 3).";
const CONFIG_UNKNOWN: &str = "The module configuration reply was lost. Its settings may have committed; readback is required before another write.";
const CONFIG_ROUTE_NOT_READY: &str =
    "The device is renewing its CAN connection. Wait for its route before configuration.";
const CONFIG_ROUTE_CHANGED: &str =
    "The module configuration route changed while awaiting its reply.";

mod reconnect;
mod layout_recovery;
mod debug_input_ownership;

#[path = "stm32_publication.rs"]
mod publication;
pub(crate) use publication::{PublicationOperation, PublicationReply, PublicationRequest};
pub(crate) mod publication_feed;
pub(crate) use publication_feed::{PublicationFence, PUBLICATION_EVIDENCE_CHANGED};
pub(crate) mod workspace;
mod inventory_service;
mod configuration_approval;
mod module_forget;
mod controller_lifecycle;
mod standalone_actions;
pub(crate) use controller_lifecycle::CONTROLLER_LIFECYCLE_OUTCOME_UNCERTAIN;
pub(crate) use module_forget::MODULE_FORGET_OUTCOME_UNCERTAIN;
pub(crate) use configuration_approval::{CanConfigurationApproval, CAN_CONFIGURATION_OUTCOME_UNCERTAIN};
pub(crate) const DEBUG_OUTCOME_UNCERTAIN: &str = "Pico debug change outcome is uncertain";
#[cfg(test)]
#[path = "stm32/pico_inventory_tests.rs"]
mod pico_inventory_tests;

#[derive(Clone)]
struct Timing {
    command: Duration,
    reconnect: Duration,
    settle: Duration,
    poll: Duration,
    heartbeat: Duration,
    ui_timeout: Duration,
    claim_timeout: Duration,
}
impl Default for Timing {
    fn default() -> Self {
        Self {
            command: Duration::from_secs(3),
            reconnect: Duration::from_secs(10),
            settle: Duration::from_millis(400),
            poll: Duration::from_millis(50),
            heartbeat: Duration::from_secs(2),
            ui_timeout: Duration::from_secs(8),
            claim_timeout: Duration::from_secs(15),
        }
    }
}

fn hex_identity(value: &str, digits: usize) -> bool {
    value.len() == digits
        && value.bytes().all(|byte| byte.is_ascii_hexdigit())
        && value.bytes().any(|byte| byte != b'0')
        && value.bytes().any(|byte| byte != b'f' && byte != b'F')
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Can,
    PicoDebug,
}
impl Role {
    fn candidate(self, port: &PortInfo) -> bool {
        match self {
            Self::Can => candidate(port),
            Self::PicoDebug => crate::pico::candidate(port),
        }
    }
    fn identity(self, serial: &str) -> Option<String> {
        match self {
            Self::Can => hex_identity(serial, 24).then(|| serial.to_ascii_lowercase()),
            Self::PicoDebug => serial
                .strip_prefix("OSG-PICO-")
                .filter(|id| id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(|id| format!("00000000{}", id.to_ascii_lowercase()))
                .filter(|id| hex_identity(id, 24)),
        }
    }
    fn serial(self, identity: &str) -> String {
        match self {
            Self::Can => identity.into(),
            Self::PicoDebug => format!("OSG-PICO-{}", &identity[8..]),
        }
    }
}

fn debug_snapshot(value: &Value) -> Result<Value, String> {
    let bad = || "Unsupported or malformed Pico debug capabilities.".to_owned();
    if value["maxDevices"] != 8 {
        return Err(bad());
    }
    let presets = value["presets"].as_array().ok_or_else(bad)?;
    let devices = value["devices"].as_array().ok_or_else(bad)?;
    let mut names = HashSet::new();
    if presets.is_empty() || presets.len() > 16 || devices.len() > 8 {
        return Err(bad());
    }
    for preset in presets {
        let name = preset
            .as_str()
            .filter(|s| crate::protocol::identifier(s, 1, 31))
            .ok_or_else(bad)?;
        if !names.insert(name) {
            return Err(bad());
        }
    }
    let mut ids = HashSet::new();
    for device in devices {
        let id = device["id"]
            .as_str()
            .filter(|s| hex_identity(s, 32))
            .ok_or_else(bad)?;
        if !ids.insert(id.to_ascii_lowercase())
            || !device["preset"].as_str().is_some_and(|s| names.contains(s))
            || !device["online"].is_boolean()
            || !device["directUsb"].is_boolean()
            || number(&device["boot"], u32::MAX as u64)
                .filter(|v| *v > 0)
                .is_none()
            || number(&device["expansionMask"], 255).is_none()
        {
            return Err(bad());
        }
        let contacts = device["contacts"].as_array().ok_or_else(bad)?;
        let axes = device["axes"].as_array().ok_or_else(bad)?;
        if contacts.len() > 152
            || axes.len() != 8
            || contacts.iter().any(|v| number(v, 151).is_none())
            || contacts
                .iter()
                .filter_map(Value::as_u64)
                .collect::<HashSet<_>>()
                .len()
                != contacts.len()
            || axes.iter().any(|v| number(v, 4095).is_none())
        {
            return Err(bad());
        }
        crate::runtime::commands(&device["definition"], 1).map_err(|_| bad())?;
    }
    Ok(value.clone())
}

fn role_snapshot(wire: &Value, expected: Option<&str>, role: Role) -> Result<Value, String> {
    if role == Role::Can {
        return snapshot(wire, expected);
    }
    let uid = wire["identity"].as_str().ok_or(INVALID)?;
    let serial = wire["serial"].as_str().ok_or(INVALID)?;
    if wire["gatewayType"] != "pico-debug-gateway"
        || wire["protocol"] != 3
        || wire["debug"] != 1
        || wire["maxVirtual"] != 8
        || !role
            .identity(serial)
            .is_some_and(|identity| identity.eq_ignore_ascii_case(uid))
    {
        return Err("Unsupported or malformed Pico debug gateway snapshot (protocol 3).".into());
    }
    let mut normalized = wire.clone();
    normalized["gatewayType"] = json!("stm32-can-gateway");
    // A debug transport cannot acquire the physical CAN publisher capability.
    normalized["controllerPublicationOverride"] = Value::Null;
    let mut state = snapshot(&normalized, expected)?;
    state["backend"] = json!("pico");
    state["gatewayType"] = json!("pico-debug-gateway");
    state["gatewaySerial"] = json!(serial);
    state["debugInventoryStream"] = wire["debugInventoryStream"].clone();
    for module in state["modules"].as_array_mut().unwrap() {
        module["usbSerialNumber"] = json!(serial);
    }
    Ok(state)
}
fn number(value: &Value, maximum: u64) -> Option<u64> {
    value.as_u64().filter(|number| *number <= maximum)
}
fn slot(value: &Value) -> Option<i64> {
    value.as_i64().filter(|slot| (-1..=9).contains(slot))
}
fn printable(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

/// Metadata only selects a candidate. A fresh protocol handshake validates
/// its role and stable UID before its inventory or controls can be used.
pub(crate) fn candidate(port: &PortInfo) -> bool {
    allowed_path(&port.path)
        && port
            .serial_number
            .as_deref()
            .is_some_and(|serial| hex_identity(serial, 24))
        && port
            .friendly_name
            .as_deref()
            .is_some_and(|name| name.to_ascii_lowercase().contains("gateway"))
        && port
            .manufacturer
            .as_deref()
            .is_some_and(|name| name.eq_ignore_ascii_case("OpenSimGear"))
}

#[derive(Clone)]
struct Profile {
    buttons: usize,
    axes: usize,
    hats: usize,
    neutral: Vec<u16>,
    usages: Vec<u8>,
    value: Value,
}
fn profile(value: &Value) -> Result<Profile, String> {
    let bad = || INVALID.to_owned();
    let buttons = number(&value["buttons"], 128).ok_or_else(bad)? as usize;
    let axes = number(&value["axes"], 8).ok_or_else(bad)? as usize;
    let hats = number(&value["hats"], 4).ok_or_else(bad)? as usize;
    if number(&value["revision"], 65_535)
        .filter(|revision| *revision > 0)
        .is_none()
    {
        return Err(bad());
    }
    let neutral = value["neutral"].as_array().ok_or_else(bad)?;
    let usages = value["axisUsage"].as_array().ok_or_else(bad)?;
    if neutral.len() != axes || usages.len() != axes {
        return Err(bad());
    }
    let neutral: Vec<u16> = neutral
        .iter()
        .map(|item| {
            number(item, 65_535)
                .map(|value| value as u16)
                .ok_or_else(bad)
        })
        .collect::<Result<_, _>>()?;
    let usages: Vec<u8> = usages
        .iter()
        .map(|item| {
            number(item, 0x38)
                .filter(|value| *value >= 0x30)
                .map(|value| value as u8)
                .ok_or_else(bad)
        })
        .collect::<Result<_, _>>()?;
    if usages.iter().copied().collect::<HashSet<_>>().len() != axes {
        return Err(bad());
    }
    Ok(Profile {
        buttons,
        axes,
        hats,
        neutral,
        usages,
        value: value.clone(),
    })
}

fn report(value: &Value, profile: &Profile) -> Result<(Vec<usize>, Vec<u16>, Vec<u8>), String> {
    let bad = || INVALID.to_owned();
    let text = value.as_str().ok_or_else(bad)?;
    let button_bytes = profile.buttons.div_ceil(8);
    let hat_bytes = profile.hats.div_ceil(2);
    let size = button_bytes + hat_bytes + 2 * profile.axes;
    if text.len() != size * 2 || size > 34 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let bytes: Vec<u8> = text
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(|_| bad())?;
            u8::from_str_radix(text, 16).map_err(|_| bad())
        })
        .collect::<Result<_, _>>()?;
    if !profile.buttons.is_multiple_of(8)
        && bytes[button_bytes - 1] & (0xff << (profile.buttons % 8)) != 0
    {
        return Err(bad());
    }
    let buttons = (0..profile.buttons)
        .filter(|index| bytes[index / 8] & (1 << (index % 8)) != 0)
        .map(|index| index + 1)
        .collect();
    let hats: Vec<u8> = (0..profile.hats)
        .map(|index| (bytes[button_bytes + index / 2] >> ((index % 2) * 4)) & 0xf)
        .collect();
    if hats.iter().any(|hat| *hat > 8)
        || (!profile.hats.is_multiple_of(2) && bytes[button_bytes + hat_bytes - 1] & 0xf0 != 0)
    {
        return Err(bad());
    }
    let offset = button_bytes + hat_bytes;
    let axes = (0..profile.axes)
        .map(|index| u16::from_le_bytes([bytes[offset + 2 * index], bytes[offset + 2 * index + 1]]))
        .collect();
    Ok((buttons, axes, hats))
}

/// Validate the complete bounded wire snapshot before producing UI state.
fn snapshot(wire: &Value, expected: Option<&str>) -> Result<Value, String> {
    let bad = || INVALID.to_owned();
    let uid = wire["identity"].as_str().ok_or_else(bad)?;
    let automatic = wire["protocol"] == 3;
    let capacity = if automatic {
        number(&wire["maxModules"], AUTOMATIC_MODULE_LIMIT as u64)
            .filter(|value| *value > 0)
            .ok_or_else(bad)? as usize
    } else {
        MODULE_LIMIT
    };
    let layout_pending = if automatic {
        &wire["layoutPending"]
    } else {
        &wire["needsApply"]
    };
    if wire["gatewayType"] != "stm32-can-gateway"
        || !matches!(wire["protocol"].as_u64(), Some(2 | 3))
        || !matches!(wire["canProtocol"].as_u64(), Some(2 | 3))
        || wire["maxModules"] != capacity
        || !hex_identity(uid, 24)
        || !wire["running"].is_boolean()
        || !layout_pending.is_boolean()
        || (automatic
            && (wire["lifecycle"] != "automatic"
                || (!wire["layoutError"].is_null()
                    && !wire["layoutError"]
                        .as_str()
                        .is_some_and(|s| printable(s, 128)))))
        || number(&wire["epoch"], u32::MAX as u64)
            .filter(|epoch| *epoch > 0)
            .is_none()
        || !wire["firmware"].as_str().is_some_and(|s| printable(s, 32))
    {
        return Err(bad());
    }
    if expected.is_some_and(|expected| !expected.eq_ignore_ascii_case(uid)) {
        return Err(
            "A different CAN gateway appeared on the serial port; reconnect the original gateway."
                .into(),
        );
    }
    let input = wire["modules"].as_array().ok_or_else(bad)?;
    if input.len() > capacity {
        return Err(bad());
    }
    let publication = publication::metadata(wire)?;
    let mut ids = HashSet::new();
    let mut nodes = HashSet::new();
    let mut pending_slots = HashSet::new();
    let mut active_slots = HashSet::new();
    let mut report_ids = HashSet::new();
    let mut modules = Vec::new();
    for module in input {
        let id = module["identity"].as_str().ok_or_else(bad)?;
        let id = id.to_ascii_lowercase();
        let (pending, active, report_id) = if automatic {
            let enabled = module["enabled"].as_bool().ok_or_else(bad)?;
            let published = module["published"].as_bool().ok_or_else(bad)?;
            let index = module["descriptorIndex"]
                .as_i64()
                .filter(|index| (-1..capacity as i64).contains(index))
                .ok_or_else(bad)?;
            let report_id = if published {
                number(&module["reportId"], 255)
                    .filter(|id| *id > 0)
                    .ok_or_else(bad)? as i64
            } else {
                if !module["reportId"].is_null() {
                    return Err(bad());
                }
                -1
            };
            if published != (index >= 0) || (published && !report_ids.insert(report_id)) {
                return Err(bad());
            }
            if wire["layoutPending"] == false
                && wire["layoutError"].is_null()
                && enabled != published
                && !publication.as_ref().is_some_and(|state| publication::permits_overlay(state,module))
            {
                return Err(bad());
            }
            (if enabled { 0 } else { -1 }, index, report_id)
        } else {
            let pending = slot(&module["pendingSlot"]).ok_or_else(bad)?;
            let active = slot(&module["activeSlot"]).ok_or_else(bad)?;
            (pending, active, if active >= 0 { active + 1 } else { -1 })
        };
        let node = number(&module["node"], capacity as u64).ok_or_else(bad)?;
        if !hex_identity(&id, 32)
            || !ids.insert(id.clone())
            || (node > 0 && !nodes.insert(node))
            || (!automatic && pending >= 0 && !pending_slots.insert(pending))
            || (active >= 0 && !active_slots.insert(active))
            || number(&module["lease"], u32::MAX as u64).is_none()
            || (!module["configurationGeneration"].is_null()
                && number(&module["configurationGeneration"], u32::MAX as u64).is_none())
            || (!automatic && pending < 0 && module["pendingProfileMatch"] == true)
            || (active < 0 && module["profileMatch"] == true)
            || ["online", "directUsb", "profileMatch", "hasInput"]
                .iter()
                .any(|key| !module[key].is_boolean())
            || (!automatic && !module["pendingProfileMatch"].is_boolean())
        {
            return Err(bad());
        }
        let discovered = profile(&module["profile"])?;
        // Snapshot reports always use the observed profile; mismatches against
        // the active USB descriptor produce neutral bytes under this profile.
        let (buttons, axes, hats) = report(&module["report"], &discovered)?;
        let label = format!("CAN device {}", &id[24..]);
        let delivering = wire["running"] == true
            && active >= 0
            && (!automatic || module["enabled"] == true
                || publication.as_ref().is_some_and(|state|publication::permits_overlay(state,module)))
            && publication.as_ref().is_none_or(|state|publication::deliverable(state,module,wire["layoutPending"]==true))
            && module["online"] == true
            && module["directUsb"] == false
            && module["profileMatch"] == true
            && module["hasInput"] == true;
        if !delivering
            && (!buttons.is_empty()
                || axes != discovered.neutral
                || hats.iter().any(|hat| *hat != 8))
        {
            return Err(bad());
        }
        let mut normalized = json!({
            "id":id,"name":label,"kind":"panel", "online":module["online"],
            "registered":pending >= 0,"active":delivering,
            "directUsb":module["directUsb"],"profileMatch":module["profileMatch"],
            "pendingProfileMatch":module["pendingProfileMatch"],
            "hasInput":module["hasInput"],"node":node,"lease":module["lease"],"boot":module["boot"],"sourceNode":module["sourceNode"],"configurationGeneration":module["configurationGeneration"],
            "pendingSlot":if automatic {Value::Null} else {json!(pending)},"activeSlot":if automatic {Value::Null} else {json!(active)},
            "enabled":if automatic {module["enabled"].clone()} else {Value::Null},
            "published":if automatic {module["published"].clone()} else {Value::Null},
            "descriptorIndex":if automatic {json!(active)} else {Value::Null},
            "reportId":if report_id >= 0 {json!(report_id)} else {Value::Null},
            "outputOnly":discovered.buttons + discovered.axes + discovered.hats == 0,
            "buttonCount":discovered.buttons,"axisCount":discovered.axes,"hatCount":discovered.hats,
            "buttons":buttons,"axes":axes,"hats":hats,"axisUsage":discovered.usages,
            "neutral":discovered.neutral,"profile":discovered.value,
            "serialNumber":id,"usbSerialNumber":uid.to_ascii_lowercase(),"hidInterface":Value::Null,
            "settings":{"label":label,"debounce":10,"inverted":false},"canConfigure":module["boot"].as_u64().is_some_and(|v|v>0) && wire["canProtocol"]==3
        });
        for key in ["publicationSlot","configuredEnabled","publicationReportId","configuredDescriptorIndex"] {
            normalized[key]=if publication.is_some(){module[key].clone()}else{Value::Null};
        }
        modules.push(normalized);
    }
    if automatic && (0..active_slots.len() as i64).any(|index| !active_slots.contains(&index)) {
        return Err(bad());
    }
    if automatic && !wire["admissionFailure"].is_null() {
        let failure = &wire["admissionFailure"];
        if !failure["identity"]
            .as_str()
            .is_some_and(|id| hex_identity(id, 32))
            || !failure["error"].as_str().is_some_and(|s| printable(s, 128))
        {
            return Err(bad());
        }
    }
    if automatic && number(&wire["rejectedAnnouncements"], u32::MAX as u64).is_none() {
        return Err(bad());
    }
    if automatic {
        if wire["canProtocol"] != 3 {
            return Err(bad());
        }
        for key in ["maxRemembered", "maxControllers"] {
            if number(&wire[key], AUTOMATIC_MODULE_LIMIT as u64)
                .filter(|value| *value > 0)
                .is_none()
            {
                return Err(bad());
            }
        }
        for key in ["activeGeneration", "pendingGeneration"] {
            if number(&wire[key], u32::MAX as u64).is_none() {
                return Err(bad());
            }
        }
        let remembered = wire["maxRemembered"].as_u64().unwrap() as usize;
        let controllers = wire["maxControllers"].as_u64().unwrap() as usize;
        if input.len() > remembered
            || active_slots.len() > controllers
            || input
                .iter()
                .filter(|module| module["enabled"] == true)
                .count()
                > controllers
        {
            return Err(bad());
        }
    }
    Ok(
        json!({"backend":"stm32","gatewaySerial":uid.to_ascii_lowercase(),
        "gatewayType":wire["gatewayType"],"protocolVersion":wire["protocol"],"canProtocol":wire["canProtocol"],
        "firmwareVersion":wire["firmware"],"epoch":wire["epoch"],"maxModules":capacity,
        "maxRemembered":wire["maxRemembered"],"maxControllers":wire["maxControllers"],"activeGeneration":wire["activeGeneration"],"pendingGeneration":wire["pendingGeneration"],
        "controllerPublicationOverride":if publication.is_some(){publication::capability()}else{Value::Null},
        "publication":publication,"publicationRevision":if wire["controllerPublicationOverride"]==publication::capability(){wire["publicationRevision"].clone()}else{Value::Null},
        "configuredGeneration":if wire["controllerPublicationOverride"]==publication::capability(){wire["configuredGeneration"].clone()}else{Value::Null},
        "effectiveGeneration":if wire["controllerPublicationOverride"]==publication::capability(){wire["effectiveGeneration"].clone()}else{Value::Null},
        "running":wire["running"],"needsReconnect":if automatic {json!(false)} else {wire["needsApply"].clone()},"needsApply":if automatic {json!(false)} else {wire["needsApply"].clone()},
        "lifecycle":if automatic {json!("automatic")} else {Value::Null},
        "configurationRouteEvents":automatic && wire["configurationRouteEvents"] == true,
        "layoutPending":if automatic {layout_pending.clone()} else {json!(false)},"layoutError":if automatic {wire["layoutError"].clone()} else {Value::Null},
        "admissionFailure":if automatic {wire["admissionFailure"].clone()} else {Value::Null},"rejectedAnnouncements":if automatic {wire["rejectedAnnouncements"].clone()} else {json!(0)},
        "reconnecting":false,"connected":true,"modules":modules,
        "hidNaming":{"supported":false,"applied":false}}),
    )
}

fn empty_state() -> Value {
    json!({"backend":"stm32","connected":false,"running":false,"needsReconnect":false,
        "needsApply":false,"reconnecting":false,"modules":[],"port":null,"ports":[],"maxModules":10})
}
struct Claim {
    incarnation: Arc<()>,
    client: String,
    seen: Instant,
    node: u64,
    lease: u64,
    direct_usb: bool,
    boot: Option<u64>,
}
struct Board {
    info: PortInfo,
    uid: String,
}
#[derive(Clone)]
struct ActionCache {
    route: Value,
    value: Value,
}
fn action_route(state: &Value, id: &str) -> Option<Value> {
    state["modules"]
        .as_array()?
        .iter()
        .find(|module| {
            module["id"] == id
                && module["online"] == true
                && module["boot"].as_u64().is_some_and(|boot| boot > 0)
        })
        .map(|module| {
            json!([
                state["epoch"],
                module["node"],
                module["lease"],
                module["boot"]
            ])
        })
}
fn configuration_generation(state: &Value, id: &str) -> Value {
    state["modules"].as_array().into_iter().flatten().find(|module| module["id"] == id)
        .map_or(Value::Null, |module| module["configurationGeneration"].clone())
}
enum GatewayConnection {
    RequestReply(Box<dyn Connection>),
    Parked(GatewaySerial),
}

struct Gateway {
    role: Role,
    factory: Box<dyn Factory>,
    connection: Option<GatewayConnection>,
    connection_incarnation: String,
    panels: Arc<PanelHub>,
    board: Option<Board>,
    state: Value,
    buffer: Vec<u8>,
    claims: HashMap<String, Claim>,
    request_id: u32,
    timing: Timing,
    cancel: Arc<AtomicBool>,
    recovery: Option<RecoverySource>,
    recovery_wake: Arc<NativeWake>,
    configs: HashMap<String, Value>,
    active_configs: HashMap<String, (u64, Option<u64>, Value)>,
    actions: HashMap<String, ActionCache>,
    action_reply: Option<Value>,
    events: HashMap<String, ActionCache>,
    events_reply: Option<Value>,
    publication_reply: Option<bool>,
    workspace: Option<Arc<workspace::Cache>>,
    reader_wake: Option<Arc<dyn Fn() + Send + Sync>>,
    publication_reconnect: bool,
    inventory_fence: Option<PublicationFence>,
    inventory_hid_fence: Option<PublicationFence>,
    inventory_attempted: Option<PublicationFence>,
    debug_watchdog: Option<Instant>,
    debug_input_leases: HashMap<String, debug_input_ownership::Lease>,
}
impl Gateway {
    fn configuration_claims(&self) -> Vec<(Instant, crate::module_configuration_routes::WriterPin)> {
        if self.connection.is_none() || self.state["connected"] != true {
            return vec![];
        }
        self.claims.iter().filter_map(|(module_id,claim)| {
            let boot = u32::try_from(claim.boot?).ok().filter(|boot|*boot > 0)?;
            let expires = claim.seen + self.timing.claim_timeout;
            (expires > Instant::now()).then(|| (expires,crate::module_configuration_routes::WriterPin {
                module_id:module_id.clone(),client_id:claim.client.clone(),boot,
            }))
        }).collect()
    }
    #[cfg(test)]
    fn new(factory: Box<dyn Factory>, timing: Timing, cancel: Arc<AtomicBool>) -> Self {
        Self::with_role(factory, timing, cancel, Role::Can)
    }
    fn with_role(
        factory: Box<dyn Factory>,
        timing: Timing,
        cancel: Arc<AtomicBool>,
        role: Role,
    ) -> Self {
        Self {
            role,
            factory,
            connection: None,
            connection_incarnation: uuid::Uuid::new_v4().to_string(),
            panels: Arc::default(),
            board: None,
            state: empty_state(),
            buffer: Vec::new(),
            claims: HashMap::new(),
            // Module replies survive a Cockpit disconnect in an immutable
            // route/request-ID cache. A new adapter needs a fresh counter origin.
            request_id: (uuid::Uuid::new_v4().as_u128() as u32).max(1),
            timing,
            cancel,
            recovery: None,
            recovery_wake: Arc::default(),
            configs: HashMap::new(),
            active_configs: HashMap::new(),
            actions: HashMap::new(),
            action_reply: None,
            events: HashMap::new(),
            events_reply: None,
            publication_reply: None,
            workspace: None,
            reader_wake: None,
            publication_reconnect: false,
            debug_watchdog: None,
            debug_input_leases: HashMap::new(),
            inventory_fence: None,
            inventory_hid_fence: None,
            inventory_attempted: None,
        }
    }
    fn ports(&mut self) -> Result<Vec<PortInfo>, String> {
        let ports = self.factory.ports()?;
        Ok(self.record_ports(ports))
    }
    fn record_ports(&mut self, ports: Vec<PortInfo>) -> Vec<PortInfo> {
        // macOS exposes call-in and call-out aliases for one CDC interface.
        let mut by_path: HashMap<String, PortInfo> = HashMap::new();
        for port in ports.into_iter().filter(|port| self.role.candidate(port)) {
            let key = port
                .path
                .replace("/dev/tty.usbmodem", "/dev/usbmodem")
                .replace("/dev/cu.usbmodem", "/dev/usbmodem");
            if !by_path.contains_key(&key) || port.path.starts_with("/dev/cu.") {
                by_path.insert(key, port);
            }
        }
        let mut ports: Vec<_> = by_path.into_values().collect();
        ports.sort_by(|a, b| a.path.cmp(&b.path));
        self.state["ports"] = json!(ports.iter().map(PortInfo::value).collect::<Vec<_>>());
        ports
    }
    fn close(&mut self) {
        self.debug_watchdog = None;
        self.debug_input_leases.clear();
        self.inventory_fence = None;
        self.inventory_hid_fence = None;
        self.inventory_attempted = None;
        // Best effort release never retries a settings commit. Firmware also
        // expires its writer lease if USB or this process disappears.
        if let Some(connection) = self.connection.as_mut() {
            for (id, claim) in &self.claims {
                if let (Some(boot), Some(epoch)) = (claim.boot, self.state["epoch"].as_u64()) {
                    self.request_id = self.request_id.wrapping_add(1).max(1);
                    let line = format!(
                        "cockpit {} {epoch} config {id} {boot} release {}\n",
                        self.request_id,
                        crate::runtime::owner(&claim.client)
                    );
                    match connection {
                        GatewayConnection::RequestReply(connection) => {
                            let _ = connection.write_all(line.as_bytes());
                        }
                        GatewayConnection::Parked(connection) => {
                            let _ = connection.send(line.as_bytes(), Instant::now() + self.timing.poll);
                        }
                    }
                }
            }
            if let GatewayConnection::RequestReply(connection) = connection {
                let _ = connection.flush();
            }
        }
        if let Some(GatewayConnection::RequestReply(mut connection)) = self.connection.take() {
            let _ = connection.set_control_lines(false, false);
        }
        self.buffer.clear();
        self.claims.clear();
        self.configs.clear();
        for cache in self.actions.values_mut() {
            if cache.value["status"] != "unsupported" {
                cache.value["status"] = json!("uncertain");
                cache.value["states"] = json!([]);
                cache.value["error"] = json!("Reconnect the device and refresh its output state.");
            }
        }
        self.state["connected"] = json!(false);
        self.state["running"] = json!(false);
        self.state["reconnecting"] = json!(false);
        self.state["port"] = Value::Null;
        for module in self.state["modules"].as_array_mut().into_iter().flatten() {
            module["online"] = json!(false);
            module["active"] = json!(false);
            module["buttons"] = json!([]);
            module["axes"] = module["neutral"].clone();
            module["hats"] = json!(vec![8; module["hatCount"].as_u64().unwrap_or(0) as usize]);
        }
    }
    fn retire_debug_inputs(&mut self, client: &str, generation: u64) {
        let now = Instant::now();
        for lease in self.debug_input_leases.values_mut() {
            if lease.owned_by(client, generation) {
                lease.expires = now;
            }
        }
    }
    fn accept(&mut self, wire: &Value) -> Result<(), String> {
        let mut state = role_snapshot(
            wire,
            self.board.as_ref().map(|board| board.uid.as_str()),
            self.role,
        )?;
        if self.state["epoch"].is_number() && self.state["epoch"] != state["epoch"] {
            self.claims.clear();
        }
        self.claims.retain(|id, claim| {
            state["modules"].as_array().unwrap().iter().any(|module| {
                module["id"].as_str() == Some(id.as_str())
                    && module["online"] == true
                    && module["node"].as_u64() == Some(claim.node)
                    && module["lease"].as_u64() == Some(claim.lease)
                    && module["directUsb"].as_bool() == Some(claim.direct_usb)
                    && module["boot"].as_u64() == claim.boot
            })
        });
        state["ports"] = self.state["ports"].clone();
        state["port"] = self.state["port"].clone();
        self.actions.retain(|id, cache| action_route(&state, id).as_ref() == Some(&cache.route)
            && configuration_generation(&self.state, id) == configuration_generation(&state, id));
        self.events.retain(|id, cache| action_route(&state, id).as_ref() == Some(&cache.route)
            && configuration_generation(&self.state, id) == configuration_generation(&state, id));
        self.configs.retain(|id, _| {
            state["modules"].as_array().unwrap().iter().any(|m| {
                m["id"] == *id
                    && m["online"] == true
                    && self.state["modules"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|previous| {
                            previous["id"] == *id
                                && previous["boot"] == m["boot"]
                                && previous["configurationGeneration"]
                                    == m["configurationGeneration"]
                        })
            })
        });
        self.active_configs.retain(|id, (boot, generation, _)| {
            state["modules"].as_array().unwrap().iter().any(|module| {
                module["id"] == *id
                    && module["boot"].as_u64() == Some(*boot)
                    && module["configurationGeneration"].as_u64() == *generation
            })
        });
        // Native receipt time is independent of firmware-provided clocks and
        // changes only when a complete wire snapshot was actually accepted.
        state["nativeSnapshotAtMs"] = json!(crate::profile_resource_sources::hid_publication::now_ms());
        self.state = state;
        Ok(())
    }
    fn exchange(&mut self, command: &str, timeout: Duration) -> Result<(), String> {
        self.exchange_guarded(command,timeout,None,None,None)
    }
    fn exchange_guarded(&mut self, command: &str, timeout: Duration, authority:Option<&AtomicBool>, control_epoch:Option<(&AtomicU64,u64)>, fence: Option<&PublicationFence>) -> Result<(), String> {
        self.action_reply = None;
        self.events_reply = None;
        self.publication_reply = None;
        if self.connection.is_none() {
            return Err(NO_CONNECTION.into());
        }
        self.request_id = self.request_id.wrapping_add(1).max(1);
        let id = self.request_id;
        let wire = if let Some(debug) = command.strip_prefix("debug ") {
            let epoch = number(&self.state["epoch"], u32::MAX as u64).ok_or(NO_CONNECTION)?;
            format!("debug {id} {epoch} {debug}\n")
        } else if command == "snapshot" {
            format!("cockpit {id} snapshot\n")
        } else {
            let epoch = number(&self.state["epoch"], u32::MAX as u64).ok_or(NO_CONNECTION)?;
            format!("cockpit {id} {epoch} {command}\n")
        };
        if wire.len() > 512 {
            return Err("Gateway command is too long.".into());
        }
        let deadline = Instant::now() + timeout;
        if self.cancel.load(Ordering::Acquire) || authority.is_some_and(|live|!live.load(Ordering::Acquire))
            || control_epoch.is_some_and(|(epoch,expected)|epoch.load(Ordering::Acquire)!=expected) {
            // An unsent obsolete request cannot close a replacement owner's
            // transport or release unrelated configuration ownership.
            return Err("The native gateway request was revoked before its serial write.".into());
        }
        if fence.is_some_and(|fence| !fence.is_current()) {
            return Err(PUBLICATION_EVIDENCE_CHANGED.into());
        }
        let (inventory_fence, inventory_hid_fence) = self.workspace.as_ref()
            .map(|cache| cache.publication.inventory_evidence()).unwrap_or_default();
        let dispatched_at = Instant::now();
        let result = (|| {
            let connection = match self.connection.as_mut().unwrap() {
                GatewayConnection::Parked(connection) => {
                    connection.send(wire.as_bytes(), deadline)?;
                    let value = connection.reply(id, deadline)?;
                    return if value["ok"].is_boolean() { Ok(value) } else { Err(INVALID.into()) };
                }
                GatewayConnection::RequestReply(connection) => connection,
            };
            connection
                .write_all(wire.as_bytes())
                .map_err(|e| format!("CAN gateway write failed: {e}"))?;
            connection
                .flush()
                .map_err(|e| format!("CAN gateway write failed: {e}"))?;
            loop {
                if self.cancel.load(Ordering::Acquire) {
                    return Err(CLOSED.into());
                }
                if Instant::now() >= deadline {
                    return Err(
                        "CAN gateway response timed out; connection and setup access were closed."
                            .into(),
                    );
                }
                while let Some(newline) = self.buffer.iter().position(|byte| *byte == b'\n') {
                    let line: Vec<_> = self.buffer.drain(..=newline).collect();
                    let line = line.strip_suffix(b"\n").unwrap_or(&line);
                    let line = line.strip_suffix(b"\r").unwrap_or(line);
                    if line.iter().all(u8::is_ascii_whitespace) {
                        continue;
                    }
                    // The human console prints a bounded identity/help banner at
                    // DTR open. Only JSON frames can satisfy machine requests.
                    if line.starts_with(b"gatewayType=") || line == b"type help for commands" {
                        continue;
                    }
                    let value: Value = serde_json::from_slice(line)
                        .map_err(|_| "CAN gateway sent malformed serial data.".to_owned())?;
                    if value["id"].as_u64() != Some(id as u64) {
                        continue;
                    }
                    if !value["ok"].is_boolean() {
                        return Err(INVALID.into());
                    }
                    return Ok(value);
                }
                let mut chunk = [0u8; 4096];
                match connection.read(&mut chunk) {
                    Ok(0) => return Err("CAN gateway was unplugged.".into()),
                    Ok(count) => {
                        if self.buffer.len() + count > FRAME_LIMIT {
                            return Err("CAN gateway serial frame exceeds 65536 bytes.".into());
                        }
                        self.buffer.extend_from_slice(&chunk[..count]);
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::TimedOut
                                | io::ErrorKind::WouldBlock
                                | io::ErrorKind::Interrupted
                        ) => {}
                    Err(e) => return Err(format!("CAN gateway serial connection failed: {e}")),
                }
            }
        })();
        match result {
            Ok(value) => {
                if self.debug_watchdog.is_some() && inventory_hid_fence.is_some() {
                    self.debug_watchdog = Some(dispatched_at + self.timing.heartbeat);
                }
                if command == "snapshot" && fence.is_some_and(|fence| !fence.is_current()) {
                    return Err(PUBLICATION_EVIDENCE_CHANGED.into());
                }
                let previous_diagnostic = (self.role == Role::Can && command == "snapshot" && fence.is_some()
                    && inventory_fence.as_ref().is_some_and(|fence| !fence.is_current()))
                    .then(|| (self.state["admissionFailure"].clone(), self.state["rejectedAnnouncements"].clone()));
                if let Err(error) = self.accept(&value["state"]) {
                    self.close();
                    return Err(error);
                }
                if let Some((warning, count)) = previous_diagnostic {
                    self.state["admissionFailure"] = warning;
                    self.state["rejectedAnnouncements"] = count;
                }
                if let Some(fence) = inventory_fence {
                    self.inventory_fence = Some(fence);
                    self.inventory_hid_fence = if self.role == Role::Can { inventory_hid_fence } else { None };
                }
                if self.role == Role::PicoDebug {
                    match debug_snapshot(&value["debug"]) {
                        Ok(debug) => {
                            for module in self.state["modules"].as_array_mut().unwrap() {
                                if let Some(device) = debug["devices"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .find(|device| device["id"] == module["id"])
                                {
                                    module["name"] = device["definition"]["name"].clone();
                                    module["settings"]["label"] =
                                        device["definition"]["name"].clone();
                                    module["kind"] = json!(match device["preset"].as_str() {
                                        Some("shifter") => "shifter",
                                        Some("pedals") => "pedals",
                                        Some("handbrake") => "handbrake",
                                        _ => "panel",
                                    });
                                }
                            }
                            self.state["debug"] = debug;
                        }
                        Err(error) => {
                            self.close();
                            return Err(error);
                        }
                    }
                    // The firmware debug inventory is attached separately from
                    // the normalized gateway snapshot. Prune leases only after
                    // both halves of the accepted state are available.
                    let current_state = &self.state;
                    self.debug_input_leases.retain(|id, lease| {
                        lease.pins(current_state, id, lease.boot)
                    });
                }
                if command.starts_with("action ") && !value["targetAction"].is_null() {
                    self.action_reply = Some(value["targetAction"].clone());
                }
                if command.starts_with("publication inspect ") {
                    self.publication_reply = value["publicationOwned"].as_bool();
                    if self.publication_reply.is_none() && value["ok"]==true {return Err("The gateway returned malformed request-scoped publication proof.".into());}
                }
                if command.starts_with("events ") && !value["targetEvents"].is_null() {
                    self.events_reply = Some(value["targetEvents"].clone());
                }
                if command.starts_with("config ") && !value["targetConfig"].is_null() {
                    if let Err(error) = crate::runtime::validate(&value["targetConfig"]) {
                        self.close();
                        return Err(error);
                    }
                    if let Some(id) = command.split_whitespace().nth(1) {
                        self.configs
                            .insert(id.into(), value["targetConfig"].clone());
                        if value["targetConfig"]["view"] == "active"
                            || value["targetConfig"]["dirty"] == false
                        {
                            if let Some(module) = self.state["modules"]
                                .as_array()
                                .unwrap()
                                .iter()
                                .find(|module| module["id"] == id)
                            {
                                if let Some(boot) = module["boot"].as_u64() {
                                    let mut active = value["targetConfig"].clone();
                                    active["view"] = json!("active");
                                    active["dirty"] = json!(false);
                                    self.active_configs.insert(
                                        id.into(),
                                        (boot, module["configurationGeneration"].as_u64(), active),
                                    );
                                }
                            }
                        }
                    }
                } else if command.starts_with("config ") && value["ok"] == true {
                    self.close();
                    return Err("The module did not return a configuration snapshot.".into());
                }
                if value["ok"] == false {
                    match value["error"].as_str().filter(|s|printable(s,256)) {
                        Some("stale_epoch")=>Err("Gateway restarted; inventory was refreshed. Review it before retrying the change.".into()),
                        Some("registration_rejected")=>Err("Gateway rejected registration: the module must be online with a compatible profile and a free slot.".into()),
                        Some("device_online")|Some("forget_online")=>Err("Disconnect the CAN device before removing its remembered identity.".into()),
                        Some("unknown_device")=>Err("This device is no longer remembered by the gateway. Refresh its inventory.".into()),
                        Some("layout_pending")=>Err("The gateway is already updating its USB controllers. Wait for it to return before another change.".into()),
                        Some("controller_capacity")|Some("inventory_full")|Some("registry_full")=>Err("The gateway has reached its device capacity. Remove an offline remembered device before adding another.".into()),
                        Some("flash_save_failed")=>Err(if command.starts_with("config ") {"The module could not save its settings. Its active settings and USB layout were preserved."} else {"Gateway could not save its registry; its USB layout was not changed."}.into()),
                        Some("writer_busy")=>Err("Another configuration client owns this module. End its setup session or wait for its lease to expire.".into()),
                        Some("writer_required")=>{self.claims.remove(command.split_whitespace().nth(1).unwrap_or(""));Err("The module setup lease ended. Start a fresh setup session before saving changes.".into())},
                        Some("invalid_profile")=>Err("The module rejected these mappings. Check duplicate contacts, expansion banks, ADC channels and HID usages.".into()),
                        Some("invalid_axis")=>Err("The module rejected an axis. Check its ADC channel, HID usage, calibration range, inversion and deadzone.".into()),
                        Some("stale_module_boot")|Some("stale_module_route")=>Err("The module restarted or changed routes. Read its settings and start a fresh setup session.".into()),
                        Some("apply_pending")=>Err("The module is still activating its previous settings. Refresh its configuration before another change.".into()),
                        Some("persistence_unavailable")=>Err("This module cannot persist settings; Apply remains available for this boot.".into()),
                        Some("configuration_timeout")=>{self.close();Err(CONFIG_UNKNOWN.into())},
                        Some("configuration_route_changed")=>Err(CONFIG_ROUTE_CHANGED.into()),
                        Some("configuration_route_not_ready")=>Err(CONFIG_ROUTE_NOT_READY.into()),
                        Some("action_timeout")=>Err(crate::actions::UNKNOWN.into()),
                        Some("action_unsupported")=>Err("This firmware does not advertise device actions.".into()),
                        Some("action_route_changed")|Some("action_route_not_ready")=>Err("The device action route changed. Refresh its actions before retrying.".into()),
                        Some(error)=>Err(format!("CAN gateway rejected the request: {error}")),
                        None=>{self.close();Err(INVALID.into())},
                    }
                } else if !value["error"].is_null() {
                    self.close();
                    Err(INVALID.into())
                } else {
                    Ok(())
                }
            }
            Err(e) => {
                self.close();
                Err(e)
            }
        }
    }
    fn open(
        &mut self,
        info: PortInfo,
        expected: Option<String>,
        deadline: Instant,
    ) -> Result<(), String> {
        self.close();
        if !self.role.candidate(&info) {
            return Err("Select an OpenSimGear CAN gateway serial port.".into());
        }
        let expected = expected
            .or_else(|| self.role.identity(info.serial_number.as_ref().unwrap()))
            .ok_or(INVALID)?;
        if self
            .board
            .as_ref()
            .is_some_and(|board| board.uid != expected)
        {
            self.active_configs.clear();
        }
        self.board = Some(Board {
            info: info.clone(),
            uid: expected,
        });
        let duplex = self.factory.gateway_duplex(&info);
        if self.role == Role::PicoDebug && duplex.is_none() {
            return Err("Pico Debug requires a streaming serial connection.".into());
        }
        self.connection = Some(match duplex {
            Some(parts) => {
                let panels = self.panels.clone();
                let publication = self.workspace.as_ref().map(|cache| cache.publication.clone()).unwrap_or_default();
                GatewayConnection::Parked(GatewaySerial::open(
                    parts?, move |record| panels.accept(record, Instant::now()),
                    &publication, self.reader_wake.clone(),
                )?)
            }
            None => {
                let mut connection = self.factory.open(&info, self.timing.poll)?;
                connection.set_control_lines(true, false)?;
                GatewayConnection::RequestReply(connection)
            }
        });
        self.connection_incarnation = uuid::Uuid::new_v4().to_string();
        self.state["port"] = json!(info.path);
        self.exchange(
            "snapshot",
            deadline
                .saturating_duration_since(Instant::now())
                .min(self.timing.command),
        )?;
        let debug_stream = self.role == Role::PicoDebug;
        if debug_stream && self.state["debugInventoryStream"] != 1 {
            self.close();
            return Err("Update Pico Debug firmware to use the inventory stream.".into());
        }
        let publication_events = self.state["controllerPublicationOverride"] == publication::capability();
        if let Some(GatewayConnection::Parked(connection)) = self.connection.as_mut() {
            if connection.supports_panel() || publication_events || debug_stream {
                if let Err(error) = connection.send(b"panel-stream\n", deadline) {
                    self.close();
                    return Err(error);
                }
            }
        }
        if debug_stream { self.debug_watchdog = Some(Instant::now() + self.timing.heartbeat); }
        Ok(())
    }
    fn sleep(&self, duration: Duration) -> Result<(), String> {
        let deadline = Instant::now() + duration;
        loop {
            if self.cancel.load(Ordering::Acquire) {
                return Err(CLOSED.into());
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(());
            }
            thread::park_timeout(remaining);
        }
    }
    fn apply(&mut self) -> Result<(), String> {
        self.apply_checked(None)
    }
    fn apply_checked(&mut self, approval: Option<(&str, controller_lifecycle::Admission)>) -> Result<(), String> {
        if self.automatic() {
            return Err("This gateway updates USB controllers automatically; manual layout Apply is unavailable.".into());
        }
        self.exchange("snapshot", self.timing.command)?;
        if let Some((hash, _)) = &approval {
            self.check_controller_lifecycle_evidence("apply", None, hash)?;
        }
        if self.state["needsApply"] != true {
            return Ok(());
        }
        let board = self.board.as_ref().ok_or(NO_CONNECTION)?;
        let expected = board.uid.clone();
        let previous_vendor = board.info.vendor_id.clone();
        let previous_product = board.info.product_id.clone();
        let target: Vec<(String, i64, Option<Value>)> = self.state["modules"]
            .as_array()
            .unwrap()
            .iter()
            .map(|m| {
                (
                    m["id"].as_str().unwrap().into(),
                    m["pendingSlot"].as_i64().unwrap(),
                    (m["pendingSlot"].as_i64().unwrap() >= 0 && m["pendingProfileMatch"] == true)
                        .then(|| m["profile"].clone()),
                )
            })
            .collect();
        // Once apply has been sent, losing its acknowledgement is ambiguous. Do
        // not send it again: reconnect and reconcile the committed registry.
        let mut watch = self.recovery.as_ref().map(|source| source.watch(&self.recovery_wake));
        let serial = self.role.serial(&expected);
        if let Some((_, admit)) = approval { admit()?; }
        let acknowledgement = self.exchange("apply", self.timing.command);
        if let Err(error) = &acknowledgement {
            if self.connection.is_some() {
                return Err(error.clone());
            }
        }
        self.claims.clear();
        self.state["reconnecting"] = json!(true);
        self.sleep(self.timing.settle)?;
        self.close();
        self.state["reconnecting"] = json!(true);
        let deadline = Instant::now() + self.timing.reconnect;
        let mut last_error = None;
        while Instant::now() < deadline && !self.cancel.load(Ordering::Acquire) {
            let found = self.reconnect_port(watch.as_mut(), &serial, &previous_vendor, &previous_product)?;
            let missing = found.is_none();
            if let Some(port) = found {
                match self.open(port, Some(expected.clone()), deadline) {
                    Ok(()) => {
                        let applied = self.state["needsApply"] == false
                            && target.iter().all(|(id, pending, expected_profile)| {
                                self.state["modules"]
                                    .as_array()
                                    .unwrap()
                                    .iter()
                                    .find(|m| m["id"].as_str() == Some(id.as_str()))
                                    .map(|m| {
                                        m["activeSlot"].as_i64() == Some(*pending)
                                            && expected_profile.as_ref().is_none_or(|expected| {
                                                m["profile"] == *expected
                                                    && m["profileMatch"] == true
                                            })
                                    })
                                    .unwrap_or(*pending == -1)
                            });
                        if applied {
                            return Ok(());
                        }
                        return Err("Gateway returned, but its requested USB layout is still pending. Review the inventory before retrying apply.".into());
                    }
                    Err(e) => last_error = Some(e),
                }
            }
            self.wait_for_reconnect(watch.as_ref(), missing, deadline)?;
        }
        self.close();
        Err(format!("CAN gateway did not return after apply. Reconnect it to inspect whether the layout committed; apply was not repeated.{}",last_error.map(|e|format!(" {e}")).unwrap_or_default()))
    }

    fn automatic(&self) -> bool {
        self.state["protocolVersion"] == 3 && self.state["lifecycle"] == "automatic"
    }

    /// Recover the same physical gateway after firmware-owned USB enumeration.
    /// This path sends only snapshots; it never replays a lifecycle mutation.
    fn recover_automatic(&mut self, deadline: Instant) -> Result<(), String> {
        let board = self.board.as_ref().ok_or(NO_CONNECTION)?;
        let uid = board.uid.clone();
        let vendor = board.info.vendor_id.clone();
        let product = board.info.product_id.clone();
        let serial = self.role.serial(&uid);
        let mut watch = self.recovery.as_ref().map(|source| source.watch(&self.recovery_wake));
        self.close();
        self.state["reconnecting"] = json!(true);
        let mut last_error = None;
        while Instant::now() < deadline && !self.cancel.load(Ordering::Acquire) {
            let found = self.reconnect_port(watch.as_mut(), &serial, &vendor, &product)?;
            let missing = found.is_none();
            if let Some(port) = found {
                match self.open(port, Some(uid.clone()), deadline) {
                    Ok(()) if self.automatic() => return Ok(()),
                    Ok(()) => {
                        self.close();
                        return Err("The gateway returned with an incompatible controller lifecycle; review its firmware before another change.".into());
                    }
                    Err(error) => last_error = Some(error),
                }
            }
            self.state["reconnecting"] = json!(true);
            self.wait_for_reconnect(watch.as_ref(), missing, deadline)?;
        }
        self.close();
        Err(format!("The same CAN gateway did not return after its USB layout changed. Reconnect it to inspect its saved state; the operation was not repeated.{}", last_error.map(|error| format!(" {error}")).unwrap_or_default()))
    }

    fn lifecycle_matches(&self, action: &str, id: &str) -> bool {
        let module = self.state["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|module| module["id"] == id);
        match (action, module) {
            ("forget", None) => true,
            ("enable", Some(module)) => module["enabled"] == true && module["published"] == true,
            ("disable", Some(module)) => module["enabled"] == false && module["published"] == false,
            ("update-profile", Some(module)) => {
                module["enabled"] == true
                    && module["published"] == true
                    && module["profileMatch"] == true
            }
            _ => false,
        }
    }

    fn automatic_snapshot(&mut self) -> Result<(), String> {
        self.automatic_snapshot_until(None)
    }

    fn automatic_snapshot_until(&mut self, operation_deadline: Option<Instant>) -> Result<(), String> {
        let command_deadline = Instant::now() + self.timing.command;
        let deadline = operation_deadline.map_or(command_deadline, |limit| limit.min(command_deadline));
        let previous = loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() { return Err(PUBLICATION_EVIDENCE_CHANGED.into()); }
            let fence = self.current_publication();
            match self.exchange_guarded("snapshot", remaining, None, None, fence.as_ref()) {
                Ok(()) if fence.is_none() && self.current_publication().is_some() => continue,
                Ok(()) => break fence,
                Err(error) if error == PUBLICATION_EVIDENCE_CHANGED => continue,
                Err(error) if self.connection.is_some() => return Err(error),
                Err(_) => {
                    let limit = operation_deadline.unwrap_or_else(|| Instant::now() + self.timing.reconnect);
                    self.recover_automatic(limit)?;
                    break None;
                }
            }
        };
        if self.state["layoutPending"] == true {
            let limit = operation_deadline.unwrap_or_else(|| Instant::now() + self.timing.reconnect);
            self.observe_layout(None, previous, limit)?;
        }
        Ok(())
    }

    fn change_controller(
        &mut self,
        action: &str,
        id: &str,
        expected_boot: Option<&Value>,
    ) -> Result<(), String> {
        self.change_controller_checked(action, id, expected_boot, None)
    }

    fn change_controller_checked(
        &mut self,
        action: &str,
        id: &str,
        expected_boot: Option<&Value>,
        approved_change: Option<(&str, Arc<dyn Fn() -> Result<(), String> + Send + Sync>)>,
    ) -> Result<(), String> {
        if !self.automatic() {
            return Err("This older gateway does not support remembered Enable, Disable or Remove. Update its firmware to use automatic controllers.".into());
        }
        if !hex_identity(id, 32) {
            return Err("Module identity must be 32 hexadecimal digits.".into());
        }
        self.automatic_snapshot()?;
        if let Some((expected, _)) = &approved_change {
            if action == "forget" {
                let evidence = self.module_forget_evidence(id)
                    .map_err(|error| format!("{} {error}", module_forget::CHANGED))?;
                if evidence["expectedRosterHash"] != *expected { return Err(module_forget::CHANGED.into()); }
            } else {
                self.check_controller_lifecycle_evidence(action, Some(id), expected)?;
            }
        }
        let module = self.state["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|module| module["id"] == id)
            .ok_or(if approved_change.is_some() {
                module_forget::CHANGED
            } else {
                "This device is no longer remembered by the gateway."
            })?;
        if let Some(expected) = expected_boot {
            if expected.as_u64().is_none_or(|boot| boot == 0)
                || expected.as_u64() != module["boot"].as_u64()
            {
                return Err("The peripheral restarted before its controller change. Refresh its state before retrying.".into());
            }
        }
        if action == "forget" && module["online"] == true {
            if approved_change.is_some() {
                return Err(module_forget::CHANGED.into());
            }
            return Err(
                "Disconnect the CAN device before removing its remembered identity.".into(),
            );
        }
        if matches!(action, "enable" | "disable")
            && self.lifecycle_matches(action, id)
            && self.state["layoutError"].is_null()
        {
            return Ok(());
        }
        if action == "update-profile" && (module["online"] != true || module["enabled"] != true) {
            return Err("Profile updates require an enabled, online device.".into());
        }
        let reviewed_target = (approved_change.is_some() && action != "forget")
            .then(|| (module["boot"].clone(), module["profile"].clone()));
        // A lost reply is ambiguous. Reconnect and inspect, never repeat the write.
        let previous = self.current_publication();
        let protected_lifecycle = approved_change.is_some() && action != "forget";
        if let Some((_, admit)) = approved_change {
            admit()?;
        }
        let acknowledgement = if protected_lifecycle {
            self.exchange_guarded(&format!("{action} {id}"), self.timing.command, None, None, previous.as_ref())
        } else {
            self.exchange(&format!("{action} {id}"), self.timing.command)
        };
        if let Err(error) = acknowledgement {
            if self.connection.is_some() {
                return Err(error);
            }
        }
        self.observe_layout(Some((action, id)), previous, Instant::now() + self.timing.reconnect)?;
        if let Some((boot, profile)) = reviewed_target {
            let verified = self.state["modules"].as_array().unwrap().iter().any(|module|
                module["id"] == id && module["boot"] == boot
                    && (action == "disable" || module["profile"] == profile));
            if !verified { return Err("The reviewed controller boot or control profile changed during publication. Refresh before retrying.".into()); }
        }
        Ok(())
    }
    fn expire_claims(&mut self, client: Option<&str>) {
        self.claims.retain(|_, claim| {
            if claim.seen.elapsed() >= self.timing.claim_timeout {
                return false;
            }
            if client == Some(claim.client.as_str()) {
                claim.seen = Instant::now();
            }
            true
        });
    }
    fn config_command(&mut self, id: &str, command: &str) -> Result<(), String> {
        self.config_command_with_timeout(id, command, self.timing.command)
    }

    fn config_command_with_timeout(&mut self, id: &str, command: &str, timeout: Duration) -> Result<(), String> {
        if !hex_identity(id, 32) {
            return Err("Module identity must be 32 hexadecimal digits.".into());
        }
        let module = self.state["modules"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|m| m["id"] == id && m["online"] == true)
            .ok_or("Reconnect the module before configuration.")?;
        let boot = module["boot"]
            .as_u64()
            .filter(|v| *v > 0)
            .ok_or("This firmware does not support runtime configuration.")?;
        self.exchange(
            &format!("config {id} {boot} {command}"),
            timeout,
        )
    }

    fn action_command(
        &mut self,
        id: &str,
        route: &mut Value,
        child: &str,
    ) -> Result<Value, String> {
        self.action_command_checked(id,route,child,None)
    }
    fn action_command_checked(
        &mut self, id:&str, route:&mut Value, child:&str,
        admission:Option<&crate::actions::StandaloneAdmission>,
    ) -> Result<Value,String> {
        if action_route(&self.state, id).as_ref() != Some(route) {
            return Err("The device action route changed. Discover its actions again.".into());
        }
        let deadline = Instant::now() + self.timing.command;
        let original = route.clone();
        let read_only = child.starts_with("describe ") || child == "state"
            || child.starts_with("ownership ");
        let result = loop {
            let previous = if read_only { self.current_publication() } else { None };
            let protected_fence=admission.and_then(|_|self.current_publication());
            if let Some(admit)=admission { admit()?; }
            let result = self.exchange_guarded(
                &format!("action {id} {} {child}", route[3]), self.timing.command,
                None,None,protected_fence.as_ref(),
            );
            if read_only
                && result.as_ref().is_err_and(|error| {
                    error == CONFIG_ROUTE_NOT_READY || error == CONFIG_ROUTE_CHANGED
                })
                && self.wait_for_command_route(previous.as_ref(), deadline, Duration::from_millis(50))?
            {
                self.exchange("snapshot", self.timing.command)?;
                let refreshed = action_route(&self.state, id)
                    .ok_or("The device went offline during action discovery.")?;
                if refreshed[0] != original[0] || refreshed[3] != original[3] {
                    return Err(
                        "The device restarted during action discovery. Discover its actions again."
                            .into(),
                    );
                }
                *route = refreshed;
            } else {
                break result;
            }
        };
        let reply = self.action_reply.take();
        if let Err(error) = result {
            // Older devices dispatch unknown actions through the settings
            // handler: ERR invalid_request plus a valid configuration snapshot.
            // Only this explicit legacy discovery reply means unsupported;
            // timeouts and malformed replies remain unknown/errors.
            if child.starts_with("describe ")
                && error.ends_with(": invalid_request")
                && reply
                    .as_ref()
                    .is_some_and(|snapshot| crate::runtime::validate(snapshot).is_ok())
            {
                return Err("This firmware does not advertise device actions.".into());
            }
            return Err(if error.contains("timed out") || error == CONFIG_UNKNOWN {
                crate::actions::UNKNOWN.into()
            } else {
                error
            });
        }
        if action_route(&self.state, id).as_ref() != Some(route) {
            return Err("The device action route changed. Discover its actions again.".into());
        }
        let reply = reply.ok_or(crate::actions::INVALID)?;
        if reply["ok"] == false {
            let error = reply["error"]
                .as_str()
                .filter(|s| printable(s, 128))
                .ok_or(crate::actions::INVALID)?;
            return Err(match error {
                "outputBusy" if admission.is_some() => crate::actions::STANDALONE_OUTPUT_OWNED.into(),
                "staleCatalogue" | "stale_catalogue" | "stale_catalogue_revision" if admission.is_some() =>
                    crate::actions::STANDALONE_CATALOGUE_CHANGED.into(),
                "failed" => crate::actions::UNKNOWN.into(),
                "unknownCommand"
                | "unknown_command"
                | "unsupported_command"
                | "unsupported"
                | "unknown" => "This firmware does not advertise device actions.".into(),
                "staleCatalogue" | "stale_catalogue" | "stale_catalogue_revision" => {
                    "The device action catalogue changed. Discover its actions again.".into()
                }
                _ => format!("The device rejected the action: {error}"),
            });
        }
        Ok(reply)
    }

    fn action_request(&mut self, id: &str, command: &str, request: &Value) -> Result<(), String> {
        self.action_request_checked(id,command,request,None)
    }
    fn action_request_checked(&mut self,id:&str,command:&str,request:&Value,
        admission:Option<crate::actions::StandaloneAdmission>,
    )->Result<(),String> {
        if !hex_identity(id, 32) {
            return Err("Module identity must be 32 hexadecimal digits.".into());
        }
        let mut route = action_route(&self.state, id)
            .ok_or("Reconnect the device before using its actions.")?;
        let generation = configuration_generation(&self.state, id);
        if !matches!(
            command,
            "action_describe" | "action_state" | "action_ownership"
        ) && request["boot"] != route[3]
        {
            return Err("The device restarted. Discover its actions again.".into());
        }
        let mut cached = self
            .actions
            .get(id)
            .filter(|cache| cache.route == route)
            .map(|cache| cache.value.clone())
            .unwrap_or_else(
                || json!({"boot":route[3],"actions":[],"states":[],"status":"unknown"}),
            );
        let mut result: Result<(), String> = (|| {
            if command == "action_describe" {
                let mut descriptors = Vec::new();
                let mut offset = 0;
                let mut catalogue_revision = None;
                let mut catalogue_total = None;
                let mut ownership = Value::Null;
                let mut ids = HashSet::new();
                loop {
                    let reply =
                        self.action_command(id, &mut route, &format!("describe {offset}"))?;
                    let (revision, total, next, page) = crate::actions::page(&reply, offset)?;
                    let capability = reply
                        .get("ownership")
                        .map(crate::output_leases::capability)
                        .transpose()?
                        .unwrap_or(Value::Null);
                    if catalogue_revision.is_some() && capability != ownership {
                        return Err(crate::actions::INVALID.into());
                    }
                    ownership = capability;
                    if catalogue_revision.is_some_and(|expected| expected != revision)
                        || catalogue_total.is_some_and(|expected| expected != total)
                    {
                        return Err("The device action catalogue changed during discovery. Discover it again.".into());
                    }
                    catalogue_revision = Some(revision);
                    catalogue_total = Some(total);
                    for action in page {
                        if !ids.insert(action["id"].as_str().unwrap().to_owned()) {
                            return Err(crate::actions::INVALID.into());
                        }
                        descriptors.push(action);
                    }
                    if let Some(next) = next {
                        offset = next;
                    } else {
                        break;
                    }
                }
                cached = json!({"boot":route[3],"catalogueRevision":catalogue_revision,"actions":descriptors,"states":[],"status":"ready","error":null,"ownership":ownership});
            }
            let revision = cached["catalogueRevision"]
                .as_u64()
                .ok_or("Discover the device actions before using them.")?;
            let descriptors = cached["actions"]
                .as_array()
                .ok_or(crate::actions::INVALID)?
                .clone();
            if matches!(
                command,
                "action_claim" | "action_claim_current" | "action_renew" | "action_release" | "action_ownership"
            ) {
                if command != "action_ownership" && cached["ownership"].is_null() {
                    return Err(
                        "This firmware does not advertise endpoint output ownership.".into(),
                    );
                }
                if command=="action_claim_current" && cached["ownership"]["fallbackPolicy"]!="capture-at-claim" {return Err("This module does not advertise atomic capture-at-claim.".into());}
                let child = crate::output_leases::child(command, request, revision, &descriptors)?;
                let reply = self.action_command(id, &mut route, &child)?;
                if command == "action_ownership" {
                    cached["ownershipPage"] = crate::output_leases::ownership_page(
                        &reply,
                        revision,
                        request["offset"].as_u64().unwrap_or(0) as usize,
                    )?;
                } else {
                    crate::output_leases::acknowledgement(&reply, revision, request, command)?;
                    if matches!(command,"action_claim"|"action_claim_current")
                        && descriptors
                            .iter()
                            .find(|a| a["id"] == request["actionId"])
                            .is_none_or(|a| a["endpoint"] != reply["endpoint"])
                    {
                        return Err(crate::actions::INVALID.into());
                    }
                    cached["lastLease"] = crate::output_leases::lease_receipt(&reply);
                }
                return Ok(());
            }
            let invocation = matches!(command, "action_invoke" | "action_invoke_owned");
            let child = if command == "action_invoke_owned" {
                if cached["ownership"].is_null() {
                    return Err(
                        "This firmware does not advertise endpoint output ownership.".into(),
                    );
                }
                if cached["status"] != "ready" {
                    return Err("Refresh the output state before invoking another action.".into());
                }
                crate::output_leases::child(command, request, revision, &descriptors)?
            } else if invocation {
                if cached["status"] != "ready" {
                    return Err("Refresh the output state before invoking another action.".into());
                }
                if request["catalogueRevision"].as_u64() != Some(revision) {
                    return Err(
                        "The device action catalogue changed. Discover its actions again.".into(),
                    );
                }
                let action = descriptors
                    .iter()
                    .find(|action| action["id"] == request["actionId"])
                    .ok_or("This action is no longer advertised by the device.")?;
                let args = crate::actions::arguments(action, &request["values"])?;
                format!(
                    "invoke {revision} {}{}",
                    action["id"].as_str().unwrap(),
                    if args.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", args.join(" "))
                    }
                )
            } else {
                "state".into()
            };
            let reply = self.action_command_checked(id, &mut route, &child,admission.as_ref())?;
            if let Some(capability) = reply.get("ownership") {
                cached["ownership"] = crate::output_leases::capability(capability)?;
            }
            if invocation && reply["id"] != request["actionId"] {
                return Err(crate::actions::INVALID.into());
            }
            let states = crate::actions::states(&reply, revision, &descriptors, invocation)?;
            if invocation {
                let existing = cached["states"]
                    .as_array_mut()
                    .ok_or(crate::actions::INVALID)?;
                for state in states {
                    existing.retain(|prior| prior["id"] != state["id"]);
                    existing.push(state);
                }
            } else {
                cached["states"] = json!(states);
            }
            cached["status"] = json!("ready");
            cached["error"] = Value::Null;
            Ok(())
        })();
        if generation != configuration_generation(&self.state, id) {
            result = Err("The device configuration changed while reading its action capabilities. Read the new configuration and discover actions again; no mutation is repeated.".into());
        }
        if let Err(error) = &result {
            cached["status"] = json!(if error.contains("does not advertise")
                || error.contains("unknown_command")
                || error.contains("unknown_gateway_command")
                || error.contains("unknown_action_command")
            {
                "unsupported"
            } else if error == crate::actions::UNKNOWN {
                "uncertain"
            } else {
                "error"
            });
            cached["error"] = json!(error);
            cached["states"] = json!([]);
        }
        cached["route"] = route.clone();
        cached["configurationGeneration"] = generation;
        self.actions.insert(
            id.into(),
            ActionCache {
                route,
                value: cached,
            },
        );
        result
    }

    fn events_request(&mut self, id: &str, command: &str, request: &Value) -> Result<(), String> {
        if !hex_identity(id, 32) {
            return Err("Module identity must be 32 hexadecimal digits.".into());
        }
        let route = action_route(&self.state, id)
            .ok_or("Reconnect the device before reading input events.")?;
        let generation = configuration_generation(&self.state, id);
        if request.get("boot").is_some_and(|boot| *boot != route[3]) {
            return Err("The device restarted. Establish a new input event baseline.".into());
        }
        let read = if command == "events_read" {
            let bounded = |key: &str| {
                request[key]
                    .as_u64()
                    .filter(|n| *n <= u32::MAX as u64)
                    .map(|n| n as u32)
            };
            Some((
                bounded("stream")
                    .filter(|n| *n > 0)
                    .ok_or("Invalid event stream.")?,
                bounded("after").ok_or("Invalid event cursor.")?,
            ))
        } else {
            None
        };
        let child = read.map_or_else(
            || "state".into(),
            |(stream, after)| format!("read {stream} {after}"),
        );
        // A failed fresh read withdraws the prior baseline; its retained
        // descriptors remain inventory metadata, never current input authority.
        self.events.remove(id);
        let result = self.exchange(
            &format!("events {id} {} {child}", route[3]),
            self.timing.command,
        );
        if action_route(&self.state, id).as_ref() != Some(&route) || configuration_generation(&self.state, id) != generation {
            return Err("The device input event route changed. Establish a new baseline.".into());
        }
        let unsupported = |worker: &mut Self| -> Result<(), String> {
            worker.events.insert(id.into(), ActionCache {
                route: route.clone(),
                value: json!({"status":"unsupported","boot":route[3],"route":route,"configurationGeneration":generation}),
            });
            Ok(())
        };
        if let Err(error) = result {
            // The existing settings fallback returns this exact rejection plus
            // a valid settings snapshot when no event handler is installed.
            // A timeout, unrelated rejection or malformed snapshot proves none
            // of those facts and must never become an unsupported marker.
            if read.is_none()
                && error == "CAN gateway rejected the request: invalid_request"
                && self.events_reply.as_ref().is_some_and(|value| crate::runtime::validate(value).is_ok())
            {
                return unsupported(self);
            }
            return Err(error);
        }
        let mut reply = self
            .events_reply
            .take()
            .ok_or(crate::panel_events::INVALID)?;
        if reply["ok"] == false {
            let error = reply["error"].as_str().filter(|s| printable(s, 128))
                .ok_or(crate::panel_events::INVALID)?;
            if read.is_none() && error == "unknownCommand"
                && reply.as_object().is_some_and(|object| object.len() == 2)
            {
                return unsupported(self);
            }
            return Err(format!("The device rejected the input event read: {error}"));
        }
        crate::panel_events::validate(&reply, read)?;
        let module = self.state["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|module| module["id"] == id)
            .ok_or(crate::panel_events::INVALID)?;
        if reply["buttonCount"] != module["buttonCount"] {
            return Err("The input event layout does not match the device's current profile. Establish a new baseline.".into());
        }
        reply["boot"] = route[3].clone();
        reply["route"] = route.clone();
        reply["configurationGeneration"] = generation;
        self.events.insert(
            id.into(),
            ActionCache {
                route,
                value: reply,
            },
        );
        Ok(())
    }

    /// An autonomous arrival can disconnect CDC during a configuration read.
    /// Retry only this read after rediscovering the same board and module boot.
    fn read_active(&mut self, id: &str, boot: Option<&Value>) -> Result<(), String> {
        if !self.automatic() {
            return self.config_command(id, "get_active");
        }
        let deadline = Instant::now() + self.timing.reconnect;
        loop {
            self.automatic_snapshot()?;
            if boot.is_some_and(|boot| {
                !self.state["modules"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|module| {
                        module["id"] == id && module["boot"] == *boot && module["online"] == true
                    })
            }) {
                return Err("Module restarted during configuration. Read its settings and start a new setup session; the commit was not repeated.".into());
            }
            let previous = self.current_publication();
            match self.config_command(id, "get_active") {
                Ok(()) => return Ok(()),
                Err(error)
                    if self.connection.is_some()
                        && error != CONFIG_ROUTE_CHANGED
                        && error != CONFIG_ROUTE_NOT_READY =>
                {
                    return Err(error)
                }
                Err(error) => {
                    if Instant::now() >= deadline {
                        return Err(error);
                    }
                    if self.connection.is_none() {
                        self.recover_automatic(deadline)?;
                    }
                    if !self.wait_for_command_route(previous.as_ref(), deadline, self.timing.poll)? {
                        return Err(error);
                    }
                }
            }
        }
    }
    fn config_commit(
        &mut self,
        id: &str,
        command: &str,
        expected: Option<&Value>,
        saved: bool,
    ) -> Result<(), String> {
        let automatic = self.automatic();
        let board = self.board.as_ref().ok_or(NO_CONNECTION)?.info.clone();
        let uid = self.board.as_ref().unwrap().uid.clone();
        let boot = self.state["modules"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["id"] == id)
            .map(|m| m["boot"].clone())
            .ok_or("Module disappeared.")?;
        let previous = self.current_publication();
        let result = self.config_command(id, command);
        if result.is_ok() {
            return self.observe_config_activation(id, &boot, automatic, previous);
        }
        if self.connection.is_some() && result.as_ref().is_err_and(|error| error != CONFIG_UNKNOWN)
        {
            return result;
        }
        // A lost reply may follow a successful commit. Reconnect and read only;
        // never replay apply/save on an ambiguous outcome.
        if automatic {
            self.recover_automatic(Instant::now() + self.timing.reconnect)?;
        } else {
            self.close();
            self.open(board, Some(uid), Instant::now() + self.timing.reconnect)?;
        }
        if !self.state["modules"]
            .as_array()
            .unwrap()
            .iter()
            .any(|m| m["id"] == id && m["boot"] == boot)
        {
            return Err("Module restarted during configuration. Read its settings and start a new setup session; the commit was not repeated.".into());
        }
        if automatic {
            self.read_active(id, Some(&boot))?;
        } else {
            self.config_command(id, "get_active")?;
        }
        let actual = self
            .configs
            .get(id)
            .ok_or("The module returned without a configuration readback.")?;
        if expected.is_none_or(|config| actual["config"] == *config)
            && (!saved || actual["generation"] == actual["savedGeneration"])
        {
            return Ok(());
        }
        Err("The commit reply was lost and readback did not confirm the requested settings. Review the module and start a new setup session; the commit was not repeated.".into())
    }
    fn decorated(&self, client: Option<&str>) -> Value {
        let mut state = self.state.clone();
        if matches!(&self.connection, Some(GatewayConnection::Parked(serial)) if serial.supports_panel()) {
            state["panelStreamSupported"] = json!(true);
        }
        let mut claims: Vec<_> = self
            .claims
            .iter()
            .filter(|(_, c)| Some(c.client.as_str()) == client)
            .map(|(id, _)| id.clone())
            .collect();
        claims.sort();
        state["claimedModules"] = json!(claims);
        let mut configs: HashMap<String, Value> = self
            .active_configs
            .iter()
            .map(|(id, (_, _, snapshot))| (id.clone(), snapshot.clone()))
            .collect();
        configs.extend(self.configs.clone());
        state["moduleConfigs"] = json!(configs);
        state["moduleActions"] = json!(self
            .actions
            .iter()
            .map(|(id, cache)| (id.clone(), cache.value.clone()))
            .collect::<HashMap<_, _>>());
        state["moduleEvents"] = json!(self
            .events
            .iter()
            .map(|(id, cache)| (id.clone(), cache.value.clone()))
            .collect::<HashMap<_, _>>());
        for module in state["modules"].as_array_mut().into_iter().flatten() {
            if let Some(config) = module["id"].as_str().and_then(|id| configs.get(id)) {
                if config["view"] == "active" || config["dirty"] == false {
                    module["settings"]["label"] = config["config"]["name"].clone();
                    module["name"] = config["config"]["name"].clone();
                }
            }
        }
        state
    }
    fn debug_command(&mut self, request: &Value, client: &str) -> Result<(), String> {
        if self.role != Role::PicoDebug || self.state["protocolVersion"] != 3 {
            return Err("This gateway does not advertise Pico debug controls. Update the Pico debug firmware.".into());
        }
        let operation = if request["command"] == "debug_describe" {
            "describe"
        } else {
            request["debugOperation"]
                .as_str()
                .ok_or("Choose a Pico debug operation.")?
        };
        let args = request.get("debugArgs").map_or(Ok(Vec::new()), |value| {
            value
                .as_array()
                .filter(|args| args.len() <= 2)
                .ok_or("Invalid Pico debug arguments.")?
                .iter()
                .map(|arg| arg.as_i64().ok_or("Pico debug arguments must be integers."))
                .collect::<Result<Vec<_>, _>>()
        })?;
        let bounded_pair = |first: i64, second_min: i64, second_max: i64| {
            args.len() == 2
                && (0..=first).contains(&args[0])
                && (second_min..=second_max).contains(&args[1])
        };
        let valid = match operation {
            "describe" | "neutral" | "reboot" | "add" | "keepalive" => args.is_empty(),
            "contact" => bounded_pair(151, 0, 1),
            "axis" => bounded_pair(7, 0, 4095),
            "turn" => bounded_pair(7, -32, 32) && args[1] != 0,
            "hat" => bounded_pair(3, -1, 7),
            "selector" => bounded_pair(7, 0, 2),
            "expansion" => bounded_pair(7, 0, 1),
            "online" | "direct" => args.len() == 1 && (0..=1).contains(&args[0]),
            _ => false,
        };
        if !valid {
            return Err("Invalid Pico debug operation or arguments.".into());
        }
        let generation = debug_input_ownership::generation(request)?;
        let (module, boot, suffix) = if operation == "add" {
            if !self.claims.is_empty() {
                return Err("End setup sessions before adding a debug device.".into());
            }
            let preset = request["preset"]
                .as_str()
                .filter(|s| crate::protocol::identifier(s, 1, 31))
                .ok_or("Choose an advertised Pico debug preset.")?;
            if !self.state["debug"]["presets"]
                .as_array()
                .is_some_and(|presets| presets.contains(&json!(preset)))
            {
                return Err("Choose an advertised Pico debug preset.".into());
            }
            ("-".to_owned(), 0, format!(" {preset}"))
        } else if operation == "describe" {
            ("-".to_owned(), 0, String::new())
        } else {
            let id = request["moduleId"]
                .as_str()
                .filter(|s| hex_identity(s, 32))
                .ok_or("Choose an available Pico debug device.")?
                .to_ascii_lowercase();
            if self
                .claims
                .get(&id)
                .is_some_and(|claim| claim.client != client)
            {
                return Err("Another Cockpit session owns this module.".into());
            }
            let device = self.state["debug"]["devices"]
                .as_array()
                .and_then(|devices| devices.iter().find(|device| device["id"] == id))
                .ok_or("Refresh the Pico debug inventory before using this device.")?;
            if generation.is_some() && debug_input_ownership::is_input(operation) && device["online"] != true {
                return Err("Bring the Pico debug device online before sending raw input.".into());
            }
            let boot = device["boot"].as_u64().ok_or(INVALID)?;
            if request
                .get("boot")
                .or_else(|| request.get("moduleBoot"))
                .is_some_and(|expected| expected.as_u64() != Some(boot))
            {
                return Err(
                    "The Pico debug device restarted. Refresh its state before retrying.".into(),
                );
            }
            (
                id,
                boot,
                args.iter().map(|arg| format!(" {arg}")).collect::<String>(),
            )
        };
        if operation == "keepalive" {
            let generation = generation.ok_or("A keepalive requires MCP debug input ownership.")?;
            let now = Instant::now();
            let current = self.debug_input_leases.get(&module).is_some_and(|lease| {
                lease.owned_by(client, generation)
                    && lease.pins(&self.state, &module, boot)
                    && lease.expires > now
            });
            if !current {
                return Err("The MCP debug input lease expired or no longer owns this device.".into());
            }
            self.debug_input_leases.get_mut(&module).unwrap().renew(now);
            return Ok(());
        }

        let has_input = debug_input_ownership::is_input(operation);
        let existing = self.debug_input_leases.get(&module).cloned();
        let mut renew_existing = false;
        if operation != "describe" {
            if let Some(lease) = existing {
                let pinned = lease.pins(&self.state, &module, boot);
                if !pinned {
                    self.debug_input_leases.remove(&module);
                } else {
                    if generation.is_some_and(|generation| !lease.owned_by(client, generation)) {
                        return Err("Another MCP client owns the Pico debug input lease.".into());
                    }
                    let expired = lease.expires <= Instant::now();
                    if has_input && generation.is_some() && !expired {
                        renew_existing = true;
                    } else {
                        // A desktop input action or a structural operation takes
                        // ownership only after the previous MCP values are neutral.
                        if operation != "neutral" {
                            self.exchange(
                                &format!("debug {module} {boot} neutral"),
                                self.timing.command,
                            )?;
                            self.debug_input_leases.remove(&module);
                            if !lease.pins(&self.state, &module, boot) {
                                return Err("The Pico debug route changed during input cleanup. Refresh its state.".into());
                            }
                        }
                    }
                }
            }
        }
        // A mutation is sent once. The shared exchange path validates epoch,
        // authoritative inventory and the bounded debug state in its reply.
        let connected = self.connection.is_some();
        let result = self.exchange(
            &format!("debug {module} {boot} {operation}{suffix}"),
            self.timing.command,
        );
        if operation != "describe" && connected && self.connection.is_none() {
            return result.map_err(|error| {
                format!("{DEBUG_OUTCOME_UNCERTAIN}. Reconnect and refresh inventory before issuing another change. {error}")
            });
        }
        result?;
        if operation == "neutral" {
            self.debug_input_leases.remove(&module);
        } else if has_input {
            if let Some(generation) = generation {
                if renew_existing {
                    if let Some(lease) = self.debug_input_leases.get_mut(&module) {
                        lease.renew(Instant::now());
                    }
                } else {
                    let lease = debug_input_ownership::Lease::new(
                        &self.state, &module, boot, client, generation, Instant::now(),
                    )?;
                    self.debug_input_leases.insert(module, lease);
                }
            }
        }
        Ok(())
    }

    fn handle(&mut self, request: &Value) -> Result<(), String> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(CLOSED.into());
        }
        if !request.is_object() || request.to_string().len() > 8192 {
            return Err("Invalid CAN gateway request.".into());
        }
        let client = request["clientId"]
            .as_str()
            .filter(|id| crate::protocol::identifier(id, 16, 80))
            .ok_or("Missing Cockpit client identity; reload the application.")?;
        let command = request["command"]
            .as_str()
            .ok_or("Missing CAN gateway command.")?;
        let module_id = request["moduleId"]
            .as_str()
            .unwrap_or("")
            .to_ascii_lowercase();
        self.expire_claims(Some(client));
        if matches!(
            command,
            "connect"
                | "disconnect"
                | "register"
                | "unregister"
                | "remove"
                | "enable"
                | "disable"
                | "forget"
                | "update-profile"
                | "apply"
                | "reconnect"
                | "save"
        ) && !self.claims.is_empty()
        {
            return Err("End setup sessions before changing the CAN gateway layout.".into());
        }
        match command {
            "debug_describe" | "debug_invoke" => self.debug_command(request, client),
            "events_state" | "events_read" => self.events_request(&module_id, command, request),
            "action_describe"
            | "action_state"
            | "action_invoke"
            | "action_claim"
            | "action_claim_current"
            | "action_renew"
            | "action_release"
            | "action_ownership"
            | "action_invoke_owned" => self.action_request(&module_id, command, request),
            "ports" => {
                self.ports()?;
                Ok(())
            }
            "status" if self.connection.is_none() => {
                self.ports()?;
                Ok(())
            }
            "status" => {
                if self.automatic() {
                    self.automatic_snapshot()?;
                } else {
                    self.exchange("snapshot", self.timing.command)?;
                }
                let held: Vec<_> = self
                    .claims
                    .iter()
                    .filter(|(_, claim)| claim.client == client)
                    .map(|(id, _)| id.clone())
                    .collect();
                for id in held {
                    if self.claims[&id].boot.is_none() {
                        continue;
                    }
                    self.config_command(&id, "get")?;
                    let owner = crate::runtime::owner(client);
                    if self
                        .configs
                        .get(&id)
                        .is_some_and(|config| config["owner"].as_u64() == Some(owner as u64))
                    {
                        self.config_command(&id, &format!("claim {owner}"))?;
                    } else {
                        self.claims.remove(&id);
                    }
                }
                Ok(())
            }
            "connect" => {
                let port = self
                    .ports()?
                    .into_iter()
                    .find(|p| request["port"] == p.path)
                    .ok_or("Select an available OpenSimGear CAN gateway port.")?;
                let prefix = if self.role == Role::Can {
                    "stm32:"
                } else {
                    "pico:"
                };
                let expected = request["gatewayId"]
                    .as_str()
                    .and_then(|id| id.strip_prefix(prefix))
                    .and_then(|serial| self.role.identity(serial));
                if expected.as_ref().is_some_and(|id| {
                    port.serial_number
                        .as_ref()
                        .is_none_or(|serial| !serial.eq_ignore_ascii_case(&self.role.serial(id)))
                }) {
                    return Err("Gateway identity does not match the selected port.".into());
                }
                self.open(port, expected, Instant::now() + self.timing.command)
            }
            "disconnect" => {
                self.close();
                Ok(())
            }
            "register" | "unregister" | "remove" => {
                if self.automatic() {
                    return Err("This gateway enables devices automatically. Use Enable, Disable or Remove for remembered devices.".into());
                }
                if !hex_identity(&module_id, 32) {
                    return Err("Module identity must be 32 hexadecimal digits.".into());
                }
                let verb = if command == "register" {
                    "register"
                } else {
                    "unregister"
                };
                self.exchange(&format!("{verb} {module_id}"), self.timing.command)
            }
            "enable" | "disable" | "forget" | "update-profile" => {
                self.change_controller(command, &module_id, request.get("boot"))
            }
            "save" if self.automatic() => {
                Err("This gateway saves controller changes automatically.".into())
            }
            "save" => self.exchange("save", self.timing.command),
            "apply" | "reconnect" => self.apply(),
            "claim" => {
                let prefer_usb = request.get("_directUsbPreferred").map_or(Ok(false), |value| {
                    value.as_bool().ok_or("Invalid internal configuration route preference.")
                })?;
                if self
                    .claims
                    .get(&module_id)
                    .is_some_and(|c| c.client != client)
                {
                    return Err("Another Cockpit session owns this module.".into());
                }
                if prefer_usb && !self.claims.get(&module_id)
                    .is_some_and(|claim| claim.client == client && claim.boot.is_some()) {
                    return Err(crate::module_configuration_routes::PREFER_USB.into());
                }
                if self.automatic() {
                    // Publication renews CAN leases before devices accept their
                    // next assignment. Probe with reads before sending claim once.
                    self.read_active(&module_id, None)?;
                } else {
                    self.exchange("snapshot", self.timing.command)?;
                }
                // Refresh may invalidate an old route/epoch claim. Preference
                // must never turn that expired session into a new CAN writer.
                if prefer_usb && !self.claims.get(&module_id)
                    .is_some_and(|claim| claim.client == client && claim.boot.is_some()) {
                    return Err(crate::module_configuration_routes::PREFER_USB.into());
                }
                let module = self.state["modules"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|m| m["id"] == module_id && m["online"] == true)
                    .ok_or("Reconnect the module before starting a session.")?;
                let claim = Claim {
                    incarnation: Arc::new(()),
                    client: client.into(),
                    seen: Instant::now(),
                    node: module["node"].as_u64().unwrap(),
                    lease: module["lease"].as_u64().unwrap(),
                    direct_usb: module["directUsb"].as_bool().unwrap(),
                    boot: module["boot"].as_u64(),
                };
                if claim.boot.is_some() {
                    self.config_command(
                        &module_id,
                        &format!("claim {}", crate::runtime::owner(client)),
                    )?;
                }
                self.claims.insert(module_id, claim);
                Ok(())
            }
            "release" => {
                if self
                    .claims
                    .get(&module_id)
                    .is_some_and(|c| c.client == client)
                {
                    if self.claims[&module_id].boot.is_some() {
                        self.config_command(
                            &module_id,
                            &format!("release {}", crate::runtime::owner(client)),
                        )?;
                    }
                    self.claims.remove(&module_id);
                }
                Ok(())
            }
            "config_read" => self.read_active(&module_id, None),
            "config_apply" | "config_apply_save" | "config_save" | "config_discard"
            | "config_reset" => {
                if !self
                    .claims
                    .get(&module_id)
                    .is_some_and(|c| c.client == client && c.boot.is_some())
                {
                    return Err(
                        "Start a fresh setup session before changing module configuration.".into(),
                    );
                }
                let owner = crate::runtime::owner(client);
                if matches!(command, "config_apply" | "config_apply_save") {
                    let commands = crate::runtime::commands(&request["config"], owner)?;
                    for child in commands {
                        self.config_command(&module_id, &child)?;
                    }
                }
                let verb = match command {
                    "config_apply" => "apply",
                    "config_apply_save" => "apply_save",
                    "config_save" => "save",
                    "config_discard" => "discard",
                    _ => "reset",
                };
                if matches!(
                    command,
                    "config_apply" | "config_apply_save" | "config_save"
                ) {
                    let expected = if command == "config_save" {
                        self.configs.get(&module_id).map(|v| v["config"].clone())
                    } else {
                        Some(request["config"].clone())
                    };
                    self.config_commit(
                        &module_id,
                        &format!("{verb} {owner}"),
                        expected.as_ref(),
                        command != "config_apply",
                    )?;
                    if self
                        .configs
                        .get(&module_id)
                        .is_some_and(|v| v["owner"].as_u64() == Some(owner as u64))
                    {
                        if let Some(module) = self.state["modules"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|m| m["id"] == module_id && m["online"] == true)
                        {
                            self.claims.insert(
                                module_id,
                                Claim {
                                    incarnation: Arc::new(()),
                                    client: client.into(),
                                    seen: Instant::now(),
                                    node: module["node"].as_u64().unwrap(),
                                    lease: module["lease"].as_u64().unwrap(),
                                    direct_usb: module["directUsb"].as_bool().unwrap(),
                                    boot: module["boot"].as_u64(),
                                },
                            );
                        }
                    }
                    Ok(())
                } else {
                    self.config_command(&module_id, &format!("{verb} {owner}"))
                }
            }
            "input" | "presence" | "add" | "configure" | "start" | "stop" => Err(
                "This action is unavailable for physical CAN devices. Inputs come from hardware."
                    .into(),
            ),
            _ => Err("Unknown CAN gateway command.".into()),
        }
    }
    fn request(&mut self, request: Value) -> Value {
        let client = request["clientId"].as_str();
        match self.handle(&request) {
            Ok(()) => json!({"ok":true,"state":self.decorated(client)}),
            Err(error) => json!({"ok":false,"error":error,"state":self.decorated(client)}),
        }
    }
}

enum Message {
    SerialWake,
    OwnershipChanged,
    Request(Value, mpsc::Sender<Value>),
    Publication(PublicationRequest,mpsc::Sender<Result<PublicationReply,String>>),
    PrepareConfiguration(String,String,bool,mpsc::Sender<Result<CanConfigurationApproval,String>>),
    ApplyConfiguration(CanConfigurationApproval,Arc<dyn Fn()->Result<(),String>+Send+Sync>,mpsc::Sender<Result<Value,String>>),
    PrepareModuleForget(String, mpsc::Sender<Result<Value,String>>),
    ApplyModuleForget(String,String,Arc<dyn Fn()->Result<(),String>+Send+Sync>,mpsc::Sender<Result<Value,String>>),
    PrepareControllerLifecycle(String,Option<String>,mpsc::Sender<Result<Value,String>>),
    ApplyControllerLifecycle(String,Option<String>,String,controller_lifecycle::Admission,mpsc::Sender<Result<Value,String>>),
    StandaloneActionRead(String,Option<(String,u64)>,mpsc::Sender<Result<Value,String>>),
    StandaloneActionInvoke(String,crate::actions::StandaloneInvocation,crate::actions::StandaloneAdmission,mpsc::Sender<Result<Value,String>>),
    RenewWorkspace(String, Option<workspace::RenewalAdmission>, mpsc::SyncSender<Result<Vec<String>, String>>),
    RetireDebugInputs(String, u64),
    Shutdown,
}
pub struct Stm32Service {
    sender: mpsc::SyncSender<Message>,
    closed: Arc<AtomicBool>,
    state: Arc<Mutex<workspace::Latest>>,
    configuration_claims: Arc<Mutex<Vec<(Instant, crate::module_configuration_routes::WriterPin)>>>,
    endpoint_activity: Arc<crate::output_leases::LeaseActivity>,
    workspace: Arc<workspace::Cache>,
    worker: Mutex<Option<thread::JoinHandle<()>>>,
    panels: Arc<PanelHub>,
}
impl Default for Stm32Service {
    fn default() -> Self {
        Self::new()
    }
}
impl Stm32Service {
    pub(crate) fn panel_capture(&self, module: &str) -> Result<Arc<PanelCapture>, String> {
        self.panels.capture(module)
    }
    pub(crate) fn output_activity(&self)->bool{self.endpoint_activity.active()}
    pub(crate) fn configuration_claims(&self) -> Vec<crate::module_configuration_routes::WriterPin> {
        if self.closed.load(Ordering::Acquire) {
            return vec![];
        }
        self.configuration_claims.lock().unwrap_or_else(|p|p.into_inner()).iter()
            .filter(|(expires,_)|*expires > Instant::now()).map(|(_,pin)|pin.clone()).collect()
    }
    pub(crate) fn cached_state(&self) -> Value {
        let state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        workspace::native_view(state.0.clone(), state.1.as_ref())
    }
    pub(crate) fn try_cached_state(&self) -> Option<Value> {
        let state = match self.state.try_lock() {
            Ok(state) => state,
            Err(std::sync::TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return None,
        };
        Some(workspace::native_view(state.0.clone(), state.1.as_ref()))
    }

    pub fn new() -> Self {
        Self::with_factory(Box::new(NativeFactory), Timing::default())
    }
    pub(crate) fn with_topology(recovery: RecoverySource) -> Self {
        Self::with_role_activity(Box::new(NativeFactory), Timing::default(), Role::Can, Arc::default(), Some(recovery))
    }
    fn with_factory(factory: Box<dyn Factory>, timing: Timing) -> Self {
        Self::with_role(factory, timing, Role::Can)
    }
    pub(crate) fn pico_debug(factory: Box<dyn Factory>) -> Self {
        Self::with_role(factory, Timing::default(), Role::PicoDebug)
    }
    pub(crate) fn pico_debug_with_activity(factory:Box<dyn Factory>,activity:Arc<crate::output_leases::LeaseActivity>)->Self{Self::with_role_activity(factory,Timing::default(),Role::PicoDebug,activity,None)}
    fn with_role(factory: Box<dyn Factory>, timing: Timing, role: Role) -> Self {
        Self::with_role_activity(factory,timing,role,Arc::default(),None)
    }
    fn with_role_activity(factory:Box<dyn Factory>,timing:Timing,role:Role,endpoint_activity:Arc<crate::output_leases::LeaseActivity>,recovery:Option<RecoverySource>)->Self{
        let mut initial = empty_state();
        if role == Role::PicoDebug { initial["backend"] = json!("pico"); }
        Self::with_role_workspace(factory, timing, role, endpoint_activity, Arc::new(workspace::Cache::new(initial)), recovery)
    }
    pub(crate) fn pico_debug_with_workspace(factory: Box<dyn Factory>, activity: Arc<crate::output_leases::LeaseActivity>, workspace: Arc<workspace::Cache>) -> Self {
        Self::with_role_workspace(factory, Timing::default(), Role::PicoDebug, activity, workspace, None)
    }
    fn with_role_workspace(factory: Box<dyn Factory>, timing: Timing, role: Role, endpoint_activity: Arc<crate::output_leases::LeaseActivity>, workspace: Arc<workspace::Cache>, recovery: Option<RecoverySource>) -> Self {
        let (sender, receiver) = mpsc::sync_channel(8);
        let closed = Arc::new(AtomicBool::new(false));
        let cancel = closed.clone();
        let mut initial = empty_state();
        if role == Role::PicoDebug {
            initial["backend"] = json!("pico");
        }
        let state = Arc::new(Mutex::new((initial, None)));
        let latest = state.clone();
        let configuration_claims = Arc::new(Mutex::new(Vec::new()));
        let latest_claims = configuration_claims.clone();
        let workspace_latest = workspace.clone();
        let panels = Arc::<PanelHub>::default();
        let worker_panels = panels.clone();
        let reader_sender = sender.clone();
        let serial_wake_pending = Arc::new(AtomicBool::new(false));
        let reader_pending = serial_wake_pending.clone();
        let worker = thread::Builder::new()
            .name("osg-stm32-cdc".into())
            .spawn(move || {
                let mut gateway = Gateway::with_role(factory, timing, cancel.clone(), role);
                if recovery.is_some() {
                    let _ = gateway.recovery_wake.bind_thread(thread::current());
                    gateway.recovery = recovery;
                }
                gateway.panels = worker_panels;
                gateway.workspace = Some(workspace_latest.clone());
                gateway.reader_wake = Some(Arc::new(move || {
                    if !reader_pending.swap(true, Ordering::AcqRel) && reader_sender.try_send(Message::SerialWake).is_err() {
                        reader_pending.store(false, Ordering::Release);
                    }
                }));
                let mut seen = Instant::now();
                while !cancel.load(Ordering::Acquire) {
                    let recover_publication = std::mem::take(&mut gateway.publication_reconnect);
                    if recover_publication || matches!(&gateway.connection, Some(GatewayConnection::Parked(serial)) if serial.ended()) {
                        if gateway.automatic() {
                            let _ = gateway.recover_automatic(Instant::now() + gateway.timing.reconnect);
                        } else {
                            gateway.close();
                        }
                        gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                    }
                    let maintained = gateway.maintain(seen);
                    let pending = receiver.try_recv();
                    let refreshed = matches!(pending, Err(mpsc::TryRecvError::Empty)) && gateway.refresh_inventory();
                    if refreshed || maintained {
                        gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                    }
                    let message = match pending {
                        Ok(message) => Ok(message),
                        Err(mpsc::TryRecvError::Disconnected) => Err(mpsc::RecvTimeoutError::Disconnected),
                        Err(mpsc::TryRecvError::Empty) => match gateway.maintenance_deadline(seen) {
                            Some(deadline) => receiver.recv_timeout(deadline.saturating_duration_since(Instant::now())),
                            None => receiver.recv().map_err(|_| mpsc::RecvTimeoutError::Disconnected),
                        },
                    };
                    match message {
                        Ok(Message::Request(request, response)) => {
                            seen = Instant::now();
                            let result = gateway.request(request);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _ = response.send(result);
                        }
                        Ok(Message::Publication(request,response)) => {
                            seen = Instant::now();
                            let result=gateway.publication(request);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::PrepareConfiguration(module,requester,reset,response)) => {
                            let result=gateway.configuration_approval(&module,&requester,reset);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::ApplyConfiguration(plan,admit,response)) => {
                            let result=gateway.apply_configuration_approval(&plan,admit);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::PrepareModuleForget(module,response)) => {
                            let result=gateway.prepare_module_forget(&module);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::ApplyModuleForget(module,expected,admit,response)) => {
                            let result=gateway.apply_module_forget(&module,&expected,admit);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::PrepareControllerLifecycle(action,module,response)) => {
                            let result=gateway.prepare_controller_lifecycle(&action,module.as_deref());
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::ApplyControllerLifecycle(action,module,expected,admit,response)) => {
                            let result=gateway.apply_controller_lifecycle(&action,module.as_deref(),&expected,admit);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::StandaloneActionRead(module,expected,response)) => {
                            seen = Instant::now();
                            let result=gateway.standalone_action_read(&module,expected.as_ref().map(|(hash,revision)|(hash.as_str(),*revision)));
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::StandaloneActionInvoke(module,invocation,admit,response)) => {
                            seen = Instant::now();
                            let result=gateway.standalone_action_invoke(&module,&invocation,admit);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _=response.send(result);
                        }
                        Ok(Message::RenewWorkspace(client, admission, response)) => {
                            let result = gateway.renew_workspace(&client, admission);
                            gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                            let _ = response.try_send(result);
                        }
                        Ok(Message::RetireDebugInputs(client, generation)) => {
                            gateway.retire_debug_inputs(&client, generation);
                        }
                        Ok(Message::SerialWake) => serial_wake_pending.store(false, Ordering::Release),
                        Ok(Message::OwnershipChanged) => {}
                        Ok(Message::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
                gateway.close();
                gateway.cache_workspace(&latest, &latest_claims, &workspace_latest);
                while let Ok(message) = receiver.try_recv() {
                    match message {
                        Message::Request(_,response)=>{let _=response.send(json!({"ok":false,"error":CLOSED,"state":gateway.decorated(None)}));}
                        Message::Publication(_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::PrepareConfiguration(_,_,_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::ApplyConfiguration(_,_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::PrepareModuleForget(_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::ApplyModuleForget(_,_,_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::PrepareControllerLifecycle(_,_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::ApplyControllerLifecycle(_,_,_,_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::StandaloneActionRead(_,_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::StandaloneActionInvoke(_,_,_,response)=>{let _=response.send(Err(CLOSED.into()));}
                        Message::RenewWorkspace(_, _, response)=>{let _=response.try_send(Err(CLOSED.into()));}
                        Message::Shutdown | Message::SerialWake | Message::OwnershipChanged | Message::RetireDebugInputs(_,_)=>{}
                    }
                }
            })
            .expect("could not start physical gateway worker");
        Self {
            sender,
            closed,
            state,
            configuration_claims,
            endpoint_activity,
            workspace,
            worker: Mutex::new(Some(worker)),
            panels,
        }
    }
    pub fn request(&self, request: Value) -> Value {
        let error = |message: &str| json!({"ok":false,"error":message,"state":self.state.lock().unwrap_or_else(|p|p.into_inner()).0.clone()});
        if self.closed.load(Ordering::Acquire) {
            return error(CLOSED);
        }
        let command=request["command"].as_str().unwrap_or("").to_owned();
        let scope=format!("{}:{}",request["moduleId"].as_str().unwrap_or(""),request["boot"].as_u64().unwrap_or(0));
        let lease=request["leaseId"].as_u64();
        let attempt=matches!(command.as_str(),"action_claim"|"action_claim_current"|"action_renew"|"action_release"|"action_invoke_owned").then(||self.endpoint_activity.begin());
        let module_id=request["moduleId"].as_str().unwrap_or("").to_owned();
        let (sender, receiver) = mpsc::channel();
        if let Err(e) = self.sender.try_send(Message::Request(request, sender)) {
            if let Some(attempt)=attempt{attempt.unsent();}
            return error(match e {
                mpsc::TrySendError::Full(_) => "CAN gateway is busy; wait for the current request.",
                mpsc::TrySendError::Disconnected(_) => CLOSED,
            });
        }
        let result=receiver.recv().unwrap_or_else(|_| error(CLOSED));
        if let Some(attempt)=attempt{let receipt=(result["ok"]==true).then(||&result["state"]["moduleActions"][&module_id]["lastLease"]);attempt.finish(&scope,&command,lease,receipt);}
        result
    }
    pub(crate) fn retire_debug_inputs(&self, client: &str, generation: u64) {
        if generation > 0 && !self.closed.load(Ordering::Acquire) {
            let _ = self.sender.try_send(Message::RetireDebugInputs(client.to_owned(), generation));
        }
    }
    pub fn shutdown(&self) {
        self.closed.store(true, Ordering::Release);
        let _ = self.sender.try_send(Message::Shutdown);
        if let Some(worker) = self.worker.lock().unwrap_or_else(|p| p.into_inner()).take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}
impl Drop for Stm32Service {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    mod configuration_approval_tests { include!("stm32/configuration_approval_tests.rs"); }
    mod workspace_tests { include!("stm32/workspace_tests.rs"); }
    mod recovery_transport {
        include!("profile_recovery_transport_stm32_tests.rs");
    }
    mod reconnect_topology {
        include!("stm32/reconnect_topology_tests.rs");
    }
    use std::{
        collections::VecDeque,
        io::{Read, Write},
    };

    const UID: &str = "10112233445566778899aabb";
    const MODULE: &str = "00112233445566778899aabbccddeeff";
    const PATH: &str = "/dev/cu.usbmodemGW1";
    const CLIENT: &str = "cockpit-client-0001";
    const NEUTRAL: &str = "0000880800000080";

    fn state() -> Value {
        json!({"gatewayType":"stm32-can-gateway","protocol":2,"canProtocol":3,
            "firmware":"0.3.0","identity":UID,"epoch":65536,"running":true,"needsApply":false,"maxModules":10,
            "modules":[{"identity":MODULE,"online":true,"directUsb":false,"node":1,"lease":65537,
                "profile":{"buttons":9,"axes":2,"hats":3,"revision":1,"axisUsage":[48,49],"neutral":[0,32768]},
                "pendingSlot":0,"activeSlot":0,"profileMatch":true,"pendingProfileMatch":true,"hasInput":true,"report":"0100870834120080"}]})
    }
    fn automatic_state() -> Value {
        let mut wire = state();
        wire["protocol"] = json!(3);
        wire["lifecycle"] = json!("automatic");
        wire["maxModules"] = json!(32);
        wire["maxRemembered"] = json!(32);
        wire["maxControllers"] = json!(32);
        wire["activeGeneration"] = json!(1);
        wire["pendingGeneration"] = json!(1);
        wire["layoutPending"] = json!(false);
        wire["layoutError"] = Value::Null;
        wire["admissionFailure"] = Value::Null;
        wire["rejectedAnnouncements"] = json!(0);
        let module = &mut wire["modules"][0];
        module["enabled"] = json!(true);
        module["published"] = json!(true);
        module["descriptorIndex"] = json!(0);
        module["reportId"] = json!(17);
        wire
    }

    pub(super) fn pico_state() -> Value {
        let mut wire = automatic_state();
        wire["gatewayType"] = json!("pico-debug-gateway");
        wire["identity"] = json!("000000000123456789abcdef");
        wire["serial"] = json!("OSG-PICO-0123456789abcdef");
        wire["debug"] = json!(1);
        wire["maxVirtual"] = json!(8);
        wire["debugInventoryStream"] = json!(1);
        wire["modules"][0]["boot"] = json!(100);
        wire
    }
    pub(super) fn debug_state() -> Value {
        json!({"maxDevices":8,"presets":["radio-panel","master-caution"],"devices":[{
            "id":MODULE,"preset":"radio-panel","online":true,"boot":100,"directUsb":false,
            "contacts":[],"axes":[0,0,0,0,0,0,0,0],"expansionMask":0,
            "definition":{"name":"Radio panel","expanderMask":0,"buttons":[[0,0,10]],"axes":[],"hats":[],"encoders":[],"selectors":[]}
        }]})
    }
    #[test]
    fn pico_role_checks_metadata_and_reuses_production_snapshot_validation() {
        let wire = pico_state();
        let state =
            role_snapshot(&wire, Some("000000000123456789abcdef"), Role::PicoDebug).unwrap();
        assert_eq!(state["backend"], "pico");
        assert_eq!(state["gatewaySerial"], "OSG-PICO-0123456789abcdef");
        assert_eq!(
            state["modules"][0]["usbSerialNumber"],
            "OSG-PICO-0123456789abcdef"
        );
        assert_eq!(state["lifecycle"], "automatic");
        assert_eq!(state["modules"][0]["reportId"], 17);
        let mut uppercase = wire.clone();
        uppercase["serial"] = json!("OSG-PICO-0123456789ABCDEF");
        uppercase["identity"] = json!("000000000123456789ABCDEF");
        assert_eq!(
            role_snapshot(
                &uppercase,
                Some("000000000123456789abcdef"),
                Role::PicoDebug
            )
            .unwrap()["gatewaySerial"],
            "OSG-PICO-0123456789ABCDEF"
        );
        assert!(role_snapshot(&wire, None, Role::Can).is_err());
        for (field, invalid) in [
            ("serial", json!("OSG-PICO-1123456789abcdef")),
            ("debug", json!(false)),
            ("maxVirtual", json!(9)),
            ("protocol", json!(2)),
        ] {
            let mut changed = wire.clone();
            changed[field] = invalid;
            assert!(role_snapshot(&changed, None, Role::PicoDebug).is_err());
        }
        let mut changed = wire.clone();
        changed["modules"][0]["report"] = json!("ff");
        assert!(role_snapshot(&changed, None, Role::PicoDebug).is_err());
    }
    #[test]
    fn malformed_debug_devices_and_definitions_are_rejected() {
        assert!(debug_snapshot(&debug_state()).is_ok());
        for (path, value) in [
            ("/maxDevices", json!(9)),
            ("/presets", json!(["radio-panel", "radio-panel"])),
            ("/devices/0/id", json!("bad")),
            ("/devices/0/preset", json!("unadvertised")),
            ("/devices/0/boot", json!(0)),
            ("/devices/0/online", json!(0)),
            ("/devices/0/directUsb", json!(0)),
            ("/devices/0/expansionMask", json!(256)),
            ("/devices/0/contacts", json!([0, 0])),
            ("/devices/0/contacts", json!([152])),
            ("/devices/0/axes", json!([0])),
            ("/devices/0/axes/0", json!(4096)),
            ("/devices/0/definition/buttons", json!([[999, 0, 0]])),
        ] {
            let mut changed = debug_state();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(debug_snapshot(&changed).is_err(), "accepted {path}");
        }
    }
    #[test]
    fn automatic_snapshot_preserves_explicit_report_ids_and_validates_32_ordered_devices() {
        let mut wire = automatic_state();
        assert_eq!(snapshot(&wire, None).unwrap()["modules"][0]["reportId"], 17);
        let mut modules = Vec::new();
        for index in 0..32 {
            let mut module = wire["modules"][0].clone();
            module["identity"] = json!(format!("{:032x}", index + 1));
            module["node"] = json!(index + 1);
            module["descriptorIndex"] = json!(index);
            module["reportId"] = json!(index + 1);
            modules.push(module);
        }
        wire["modules"] = json!(modules);
        let decoded = snapshot(&wire, None).unwrap();
        assert_eq!(decoded["maxModules"], 32);
        assert_eq!(decoded["modules"].as_array().unwrap().len(), 32);
        assert_eq!(decoded["needsReconnect"], false);
        assert_eq!(decoded["lifecycle"], "automatic");
        wire["modules"][31]["descriptorIndex"] = json!(30);
        assert!(snapshot(&wire, None).is_err());
    }

    #[test]
    fn automatic_snapshots_keep_offline_ghosts_and_online_disabled_configuration_routes() {
        let mut wire = automatic_state();
        wire["modules"][0]["online"] = json!(false);
        wire["modules"][0]["report"] = json!(NEUTRAL);
        let decoded = snapshot(&wire, None).unwrap();
        assert_eq!(decoded["modules"][0]["published"], true);
        assert_eq!(decoded["modules"][0]["enabled"], true);
        assert_eq!(decoded["modules"][0]["active"], false);
        let module = &mut wire["modules"][0];
        module["online"] = json!(true);
        module["enabled"] = json!(false);
        module["published"] = json!(false);
        module["descriptorIndex"] = json!(-1);
        module["reportId"] = Value::Null;
        module["profileMatch"] = json!(false);
        module["boot"] = json!(100);
        let decoded = snapshot(&wire, None).unwrap();
        assert_eq!(decoded["modules"][0]["canConfigure"], true);
        assert_eq!(decoded["modules"][0]["active"], false);
    }

    #[test]
    fn rejects_malformed_automatic_lifecycle_order_identity_and_diagnostics() {
        for (path, value) in [
            ("/lifecycle", json!("manual")),
            ("/maxModules", json!(33)),
            ("/canProtocol", json!(2)),
            ("/maxRemembered", json!(0)),
            ("/maxControllers", json!(33)),
            ("/activeGeneration", json!(-1)),
            ("/pendingGeneration", json!(4294967296u64)),
            ("/layoutPending", json!("true")),
            ("/layoutError", json!({})),
            ("/rejectedAnnouncements", json!(-1)),
            ("/admissionFailure", json!({"identity":MODULE,"error":""})),
            ("/modules/0/enabled", json!(false)),
            ("/modules/0/published", json!(false)),
            ("/modules/0/descriptorIndex", json!(1)),
            ("/modules/0/reportId", json!(0)),
            ("/modules/0/reportId", json!(256)),
        ] {
            let mut changed = automatic_state();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(snapshot(&changed, None).is_err(), "accepted {path}");
        }
        for key in [
            "canProtocol",
            "maxRemembered",
            "maxControllers",
            "activeGeneration",
            "pendingGeneration",
        ] {
            for omitted in [false, true] {
                let mut changed = automatic_state();
                if omitted {
                    changed.as_object_mut().unwrap().remove(key);
                } else {
                    changed[key] = Value::Null;
                }
                assert!(
                    snapshot(&changed, None).is_err(),
                    "accepted absent/null {key}"
                );
            }
        }
        let mut wire = automatic_state();
        wire["admissionFailure"] = json!({"identity":MODULE,"error":"registry_full"});
        wire["rejectedAnnouncements"] = json!(4);
        assert_eq!(
            snapshot(&wire, None).unwrap()["admissionFailure"]["error"],
            "registry_full"
        );
        let mut crowded = automatic_state();
        let mut second = crowded["modules"][0].clone();
        second["identity"] = json!("11112233445566778899aabbccddeeff");
        second["node"] = json!(2);
        second["descriptorIndex"] = json!(1);
        second["reportId"] = json!(18);
        crowded["modules"].as_array_mut().unwrap().push(second);
        assert!(snapshot(&crowded, None).is_ok());
        for key in ["maxRemembered", "maxControllers"] {
            let mut reduced = crowded.clone();
            reduced[key] = json!(1);
            assert!(
                snapshot(&reduced, None).is_err(),
                "accepted inventory exceeding {key}"
            );
        }
    }
    #[test]
    fn preserves_can_contract_version_for_legacy_and_cyphal_gateways() {
        for version in [2, 3] {
            let mut wire = state();
            wire["canProtocol"] = json!(version);
            let decoded = snapshot(&wire, Some(UID)).unwrap();
            assert_eq!(decoded["canProtocol"], version);
        }
        let mut wire = state();
        wire["canProtocol"] = json!(4);
        assert!(snapshot(&wire, None).is_err());
    }
    #[test]
    fn accepts_actual_c_firmware_formatter_conformance_vectors() {
        let fixtures: Value =
            serde_json::from_str(include_str!("../tests/fixtures/stm32-gateway-v2.json")).unwrap();
        for (name, envelope) in fixtures.as_object().unwrap() {
            let parsed = snapshot(&envelope["state"], Some("0123456789abcdef01234567"));
            assert!(parsed.is_ok(), "{name}: {parsed:?}");
            let parsed = parsed.unwrap();
            let module = &parsed["modules"][0];
            if name == "active_report" {
                assert_eq!(module["buttonCount"], 128);
                assert_eq!(module["hatCount"], 4);
                assert_eq!(module["hats"], json!([0, 7, 8, 8]));
                assert_eq!(
                    module["axes"],
                    json!([5139, 5653, 6167, 6681, 7195, 7709, 8223, 8737])
                );
                assert_eq!(module["active"], true);
            } else {
                assert_eq!(module["buttons"], json!([]), "{name}");
                assert_eq!(module["axes"], module["neutral"], "{name}");
                assert_eq!(module["active"], false, "{name}");
            }
            assert_eq!(
                module["pendingProfileMatch"],
                envelope["state"]["modules"][0]["pendingProfileMatch"]
            );
        }
    }
    #[test]
    fn accepts_actual_c_automatic_lifecycle_formatter_vectors() {
        let fixtures: Value =
            serde_json::from_str(include_str!("../tests/fixtures/stm32-gateway-v3.json")).unwrap();
        assert_eq!(fixtures.as_object().unwrap().len(), 11);
        assert_eq!(
            fixtures["staged_disabled"]["state"]["modules"][0]["enabled"],
            false
        );
        assert_eq!(
            fixtures["staged_disabled"]["state"]["modules"][0]["published"],
            true
        );
        for (name, envelope) in fixtures.as_object().unwrap() {
            let decoded = snapshot(&envelope["state"], Some("0123456789abcdef01234567"));
            assert!(decoded.is_ok(), "{name}: {decoded:?}");
            let decoded = decoded.unwrap();
            let module = &decoded["modules"][0];
            assert_eq!(decoded["protocolVersion"], 3);
            assert_eq!(decoded["lifecycle"], "automatic");
            assert_eq!(
                module["enabled"],
                envelope["state"]["modules"][0]["enabled"]
            );
            assert_eq!(
                module["published"],
                envelope["state"]["modules"][0]["published"]
            );
            assert_eq!(
                module["reportId"],
                envelope["state"]["modules"][0]["reportId"]
            );
            if name == "active_report" {
                assert_eq!(module["active"], true);
            } else {
                assert_eq!(module["active"], false, "{name}");
                assert_eq!(module["buttons"], json!([]));
                assert_eq!(module["axes"], module["neutral"], "{name}");
                assert!(
                    module["hats"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .all(|hat| *hat == 8),
                    "{name}"
                );
            }
        }
    }
    fn info(path: &str) -> PortInfo {
        PortInfo {
            path: path.into(),
            serial_number: Some(UID.into()),
            vendor_id: Some("1234".into()),
            product_id: Some("abcd".into()),
            manufacturer: Some("OpenSimGear".into()),
            friendly_name: Some("CAN Gateway Rev A".into()),
        }
    }
    fn timing() -> Timing {
        // Normal mock exchanges must tolerate runner scheduling, rather than
        // accidentally exercising timeout/recovery on an already-buffered reply.
        // Deadline-specific assertions opt into their short budgets explicitly.
        Timing {
            command: Duration::from_secs(1),
            reconnect: Duration::from_secs(3),
            settle: Duration::from_millis(1),
            poll: Duration::from_millis(1),
            heartbeat: Duration::from_millis(5),
            ui_timeout: Duration::from_secs(1),
            claim_timeout: Duration::from_secs(1),
        }
    }
    #[test]
    fn validates_and_decodes_packed_buttons_hats_axes_at_generic_bounds() {
        let decoded = snapshot(&state(), Some(UID)).unwrap();
        assert_eq!(decoded["modules"][0]["buttons"], json!([1]));
        assert_eq!(decoded["modules"][0]["hats"], json!([7, 8, 8]));
        assert_eq!(decoded["modules"][0]["axes"], json!([4660, 32768]));
        assert_eq!(decoded["modules"][0]["reportId"], 1);
        let mut maximum = state();
        maximum["modules"][0]["profile"] = json!({"buttons":128,"axes":8,"hats":4,"revision":65535,
            "axisUsage":[48,49,50,51,52,53,54,55],"neutral":[0,0,0,0,0,0,0,0]});
        maximum["modules"][0]["report"] =
            json!(format!("{}808888{}", "00".repeat(15), "00".repeat(16)));
        let decoded = snapshot(&maximum, None).unwrap();
        assert_eq!(decoded["modules"][0]["buttons"], json!([128]));
        assert_eq!(decoded["modules"][0]["hats"], json!([8, 8, 8, 8]));
    }
    #[test]
    fn rejects_invalid_capabilities_identity_slots_reports_and_unowned_input() {
        let mutations = [
            ("/gatewayType", json!("stm32-can-bringup")),
            ("/protocol", json!(1)),
            ("/canProtocol", json!(1)),
            ("/maxModules", json!(11)),
            ("/identity", json!("000000000000000000000000")),
            ("/epoch", json!(4294967296u64)),
            ("/epoch", json!(0)),
            ("/modules/0/identity", json!("ff".repeat(16))),
            ("/modules/0/profile/buttons", json!(129)),
            ("/modules/0/profile/revision", json!(0)),
            ("/modules/0/profile/hats", json!(5)),
            ("/modules/0/profile/axes", json!(9)),
            ("/modules/0/profile/axisUsage", json!([48, 48])),
            ("/modules/0/profile/neutral", json!([0, 65536])),
            ("/modules/0/pendingSlot", json!(10)),
            ("/modules/0/activeSlot", json!(-2)),
            ("/modules/0/report", json!("0100870934120080")),
            ("/modules/0/report", json!("0180870834120080")),
            ("/modules/0/report", json!("0100878834120080")),
            ("/modules/0/report", json!("00")),
            ("/modules/0/report", json!("xx".repeat(8))),
            ("/modules/0/directUsb", json!(true)),
            ("/modules/0/profileMatch", json!(false)),
            ("/modules/0/hasInput", json!(false)),
            ("/running", json!(false)),
        ];
        for (path, value) in mutations {
            let mut changed = state();
            *changed.pointer_mut(path).unwrap() = value;
            assert!(snapshot(&changed, None).is_err(), "accepted {path}");
        }
        let mut duplicate = state();
        let module = duplicate["modules"][0].clone();
        duplicate["modules"].as_array_mut().unwrap().push(module);
        assert!(snapshot(&duplicate, None).is_err());
        assert!(snapshot(&state(), Some("99992233445566778899aabb"))
            .unwrap_err()
            .contains("different CAN gateway"));
        let mut offline = state();
        offline["modules"][0]["online"] = json!(false);
        offline["modules"][0]["report"] = json!(NEUTRAL);
        let decoded = snapshot(&offline, None).unwrap();
        assert_eq!(decoded["modules"][0]["activeSlot"], 0);
        assert_eq!(decoded["modules"][0]["registered"], true);
        assert_eq!(decoded["modules"][0]["active"], false);
    }

    struct Mock {
        state: Value,
        ports: Vec<PortInfo>,
        writes: Vec<String>,
        opened: Vec<String>,
        lines: Vec<(bool, bool)>,
        fragment: usize,
        read_stall_once: Option<Duration>,
        stale: bool,
        timeout: Option<String>,
        malformed: bool,
        oversized: bool,
        drop_apply_ack: bool,
        fail_apply: bool,
        keep_pending: bool,
        swap_identity: bool,
        restart_on_register: bool,
        new_path: Option<String>,
        config_read_failures: usize,
        approval_config: Option<Value>,
        approval_active_name: Option<String>,
        approval_outer_error: Option<&'static str>,
        config_route_not_ready: usize,
        config_restart: bool,
        drop_config_ack: bool,
        disconnect_config_read_once: bool,
        disconnect_config_snapshot: bool,
        reject_old_path: bool,
        lifecycle_action: Option<String>,
        drop_lifecycle_ack: bool,
        fail_lifecycle: bool,
        disconnect_snapshot_once: bool,
        forget_race: bool,
        action_enabled: bool,
        drop_standalone_invoke_ack: bool,
        action_error: Option<&'static str>,
        action_replies: VecDeque<Value>,
        action_outer_error: Option<&'static str>,
    }
    type Context = Arc<Mutex<Mock>>;
    struct MockFactory(Context);
    struct MockConnection {
        context: Context,
        data: VecDeque<u8>,
    }
    impl Factory for MockFactory {
        fn ports(&mut self) -> Result<Vec<PortInfo>, String> {
            Ok(self.0.lock().unwrap().ports.clone())
        }
        fn open(&mut self, port: &PortInfo, _: Duration) -> Result<Box<dyn Connection>, String> {
            let mut context = self.0.lock().unwrap();
            context.opened.push(port.path.clone());
            if context.reject_old_path
                && context
                    .ports
                    .iter()
                    .all(|candidate| candidate.path != port.path)
            {
                return Err("The former CDC path is no longer present.".into());
            }
            drop(context);
            Ok(Box::new(MockConnection {
                context: self.0.clone(),
                data: b"gatewayType=stm32-can-gateway protocol=2\r\ntype help for commands\r\n"
                    .iter()
                    .copied()
                    .collect(),
            }))
        }
    }
    impl Read for MockConnection {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let stall = self.context.lock().unwrap().read_stall_once.take();
            if let Some(stall) = stall {
                thread::sleep(stall);
            }
            if self.data.is_empty() {
                thread::sleep(Duration::from_millis(1));
                return Err(io::ErrorKind::TimedOut.into());
            }
            let count = buffer
                .len()
                .min(self.data.len())
                .min(self.context.lock().unwrap().fragment);
            for byte in buffer.iter_mut().take(count) {
                *byte = self.data.pop_front().unwrap();
            }
            Ok(count)
        }
    }
    impl Write for MockConnection {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            let text = std::str::from_utf8(bytes).unwrap();
            let tokens: Vec<_> = text.split_whitespace().collect();
            if tokens[0] == "debug" {
                let mut context = self.context.lock().unwrap();
                context.writes.push(text.into());
                let debug = debug_state();
                self.data.extend(format!("{}\n", json!({"id":tokens[1].parse::<u32>().unwrap(),"ok":true,"state":context.state,"debug":debug})).as_bytes());
                return Ok(bytes.len());
            }
            assert_eq!(tokens[0], "cockpit");
            let id: u32 = tokens[1].parse().unwrap();
            let mut context = self.context.lock().unwrap();
            context.writes.push(text.into());
            let mutation = tokens[2] != "snapshot";
            let command = if mutation { tokens[3] } else { tokens[2] };
            if command == "snapshot" && context.disconnect_snapshot_once {
                context.disconnect_snapshot_once = false;
                if let Some(path) = context.new_path.clone() {
                    context.ports[0].path = path;
                }
                return Ok(bytes.len());
            }
            if command == "snapshot" && !context.keep_pending {
                if let Some(action) = context.lifecycle_action.take() {
                    context.state["layoutPending"] = json!(false);
                    if action == "forget" {
                        context.state["modules"] = json!([]);
                    } else {
                        let module = &mut context.state["modules"][0];
                        let enabled = module["enabled"] == true;
                        module["published"] = json!(enabled);
                        module["descriptorIndex"] = json!(if enabled { 0 } else { -1 });
                        module["reportId"] = if enabled { json!(17) } else { Value::Null };
                        module["profileMatch"] = json!(enabled);
                    }
                    if let Some(path) = context.new_path.clone() {
                        context.ports[0].path = path;
                    }
                    if context.swap_identity {
                        context.state["identity"] = json!("99992233445566778899aabb");
                    }
                }
            }
            if context.timeout.as_deref() == Some(command) {
                return Ok(bytes.len());
            }
            if context.malformed {
                self.data.extend(b"{broken\n");
                return Ok(bytes.len());
            }
            if context.oversized {
                self.data.extend(vec![b'x'; FRAME_LIMIT + 1]);
                return Ok(bytes.len());
            }
            let mut error = None;
            let mut target_config = Value::Null;
            let mut target_action = Value::Null;
            let mut target_events = Value::Null;
            if context.restart_on_register && command == "register" {
                context.state["epoch"] = json!(131072);
            }
            if mutation
                && tokens[2].parse::<u64>().unwrap() != context.state["epoch"].as_u64().unwrap()
            {
                error = Some("stale_epoch");
            } else {
                match command {
                    "events" => {
                        error = context.action_outer_error;
                        assert_eq!(tokens[4], MODULE);
                        assert_eq!(tokens[5], "100");
                        if context.config_restart {
                            context.state["modules"][0]["boot"] = json!(101);
                        }
                        target_events = if let Some(reply) = context.action_replies.pop_front() {
                            reply
                        } else if let Some(error) = context.action_error {
                            json!({"ok":false,"error":error})
                        } else {
                            let mut reply = json!({"ok":true,"schemaVersion":1,"stream":1,"head":2,"oldest":1,"overflow":0,"buttonCount":9,"held":vec![false;9],"encoderButtons":[]});
                            if tokens[6] == "read" {
                                reply["after"] = json!(0);
                                reply["next"] = json!(2);
                                reply["more"] = json!(false);
                                reply["events"] = json!([{"sequence":1,"control":0,"pressed":true},{"sequence":2,"control":0,"pressed":false}]);
                            }
                            reply
                        };
                    }
                    "action" => {
                        assert_eq!(tokens[4], MODULE);
                        assert_eq!(tokens[5], "100");
                        error = context.action_outer_error;
                        if let Some(reply) = context.action_replies.pop_front() {
                            target_action = reply;
                        } else if let Some(error) = context.action_error {
                            target_action = json!({"ok":false,"error":error});
                        } else if context.config_route_not_ready > 0 {
                            context.config_route_not_ready -= 1;
                            error = Some("configuration_route_not_ready");
                        } else {
                            target_action = match tokens[6] {
                                "describe" => {
                                    json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"ownership":{"schemaVersion":1,"scope":"endpoint","maxLeaseMs":5000},"total":1,"next":null,"actions":[{"id":"led.set_enabled","label":"LED","endpoint":"led","semantics":"setter","readable":true,"parameters":[{"id":"enabled","label":"Enabled","type":"boolean"}]}]})
                                }
                                "state" => {
                                    json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"states":[{"id":"led.set_enabled","values":[context.action_enabled]}]})
                                }
                                "invoke" => {
                                    assert_eq!(tokens[7], "1");
                                    assert_eq!(tokens[8], "led.set_enabled");
                                    context.action_enabled = tokens[9] == "1";
                                    if context.drop_standalone_invoke_ack { return Ok(bytes.len()); }
                                    json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"id":"led.set_enabled","values":[context.action_enabled]})
                                }
                                _ => panic!("unexpected action"),
                            };
                        }
                    }
                    "enable" | "disable" | "forget" | "update-profile" => {
                        assert_eq!(tokens[4], MODULE);
                        if command == "forget" && context.forget_race {
                            context.state["modules"][0]["online"] = json!(true);
                        }
                        if context.fail_lifecycle {
                            error = Some("flash_save_failed");
                        } else if command == "forget"
                            && context.state["modules"][0]["online"] == true
                        {
                            error = Some("device_online");
                        } else {
                            context.state["layoutPending"] = json!(true);
                            if command != "forget" {
                                context.state["modules"][0]["enabled"] =
                                    json!(command != "disable");
                            }
                            context.state["modules"][0]["report"] = json!(NEUTRAL);
                            context.lifecycle_action = Some(command.into());
                            if let Some(path) = context.new_path.clone() {
                                context.ports[0].path = path;
                            }
                        }
                    }
                    "register" => {
                        assert_eq!(tokens[4], MODULE);
                        context.state["modules"][0]["pendingSlot"] = json!(0);
                        context.state["modules"][0]["pendingProfileMatch"] = json!(true);
                        context.state["needsApply"] =
                            json!(context.state["modules"][0]["activeSlot"] != 0);
                    }
                    "unregister" => {
                        assert_eq!(tokens[4], MODULE);
                        context.state["modules"][0]["pendingSlot"] = json!(-1);
                        context.state["modules"][0]["pendingProfileMatch"] = json!(false);
                        context.state["needsApply"] = json!(true);
                    }
                    "apply" if context.fail_apply => error = Some("flash_save_failed"),
                    "apply" => {}
                    "snapshot" | "save" => {}
                    "config" => {
                        assert_eq!(tokens[4], MODULE);
                        if let Some(mut config) = context.approval_config.clone() {
                            let child = tokens[6];
                            if child == "if_revision" {
                                if context.drop_config_ack { context.drop_config_ack=false; return Ok(bytes.len()); }
                                if tokens[7].parse::<u64>().unwrap() != config["revision"].as_u64().unwrap() {
                                    error=Some("revision_changed");
                                } else {
                                    assert!(matches!(tokens[8],"reset"|"discard"));
                                    config["revision"]=json!(config["revision"].as_u64().unwrap()+1);
                                    config["dirty"]=json!(false);
                                    context.approval_config=Some(config.clone());
                                }
                            } else if child == "release" {
                                config["owner"]=json!(0);context.approval_config=Some(config.clone());
                            } else if child == "get_active" {
                                config["view"]=json!("active");config["dirty"]=json!(false);
                                config["config"]["name"]=json!(context.approval_active_name.as_deref().unwrap_or("Active pedals"));
                            } else { assert!(matches!(child,"get"|"claim")); }
                            target_config=config;
                            if child == "if_revision" {
                                if let Some(token) = context.approval_outer_error {
                                    error = Some(token);
                                    target_config = Value::Null;
                                }
                            }
                        } else {
                        let pending = tokens[6] == "apply_save";
                        assert!(pending || matches!(tokens[6], "get_active" | "claim" | "release"));
                        if (pending && context.drop_config_ack)
                            || (!pending && context.disconnect_config_read_once)
                        {
                            context.drop_config_ack = false;
                            context.disconnect_config_read_once = false;
                            if let Some(path) = context.new_path.clone() {
                                context.ports[0].path = path;
                            }
                            if context.config_restart {
                                context.state["modules"][0]["boot"] = json!(101);
                            }
                            return Ok(bytes.len());
                        }
                        if pending && context.disconnect_config_snapshot {
                            context.disconnect_config_snapshot = false;
                            context.disconnect_snapshot_once = true;
                            context.state["layoutPending"] = json!(true);
                            context.lifecycle_action = Some("update-profile".into());
                            context.state["modules"][0]["report"] = json!(NEUTRAL);
                        }
                        if context.config_route_not_ready > 0 {
                            context.config_route_not_ready -= 1;
                            error = Some("configuration_route_not_ready");
                        } else if !pending && context.config_read_failures > 0 {
                            context.config_read_failures -= 1;
                            context.state["modules"][0]["lease"] = json!(65538);
                            context.state["modules"][0]["configurationGeneration"] = json!(2);
                            if context.config_restart {
                                context.state["modules"][0]["boot"] = json!(101);
                            }
                            error = Some("configuration_route_changed");
                        } else {
                            let owner = if tokens[6] == "claim" {
                                tokens[7].parse::<u32>().unwrap()
                            } else if tokens[6] == "release" {
                                0
                            } else {
                                17
                            };
                            target_config = json!({"generation":2,"savedGeneration":2,"owner":owner,
                                "dirty":false,"pendingApply":pending,"view":"active","valid":true,
                                "config":{"name":"Saved pedals","expanderMask":0,"buttons":[[0,0,0]],
                                    "axes":[],"hats":[],"encoders":[],"selectors":[]}});
                        }
                        }
                    }
                    _ => panic!("unexpected command {command}"),
                }
            }
            let ack = context.state.clone();
            if matches!(command, "enable" | "disable" | "forget" | "update-profile")
                && error.is_none()
                && context.drop_lifecycle_ack
            {
                return Ok(bytes.len());
            }
            if command == "apply" && error.is_none() {
                if !context.keep_pending {
                    context.state["needsApply"] = json!(false);
                    context.state["modules"][0]["activeSlot"] =
                        context.state["modules"][0]["pendingSlot"].clone();
                    if context.state["modules"][0]["activeSlot"] == -1 {
                        context.state["modules"][0]["profileMatch"] = json!(false);
                        context.state["modules"][0]["report"] = json!(NEUTRAL);
                    }
                }
                if let Some(path) = context.new_path.clone() {
                    context.ports[0].path = path;
                }
                if context.swap_identity {
                    context.state["identity"] = json!("99992233445566778899aabb");
                }
                if context.drop_apply_ack {
                    return Ok(bytes.len());
                }
            }
            if context.stale {
                self.data
                    .extend(b"{\"id\":0,\"ok\":true,\"state\":{\"identity\":\"wrong\"}}\n");
            }
            self.data.extend(
                format!(
                    "{}\n",
                    json!({"id":id,"ok":error.is_none(),"error":error,"state":ack,"targetConfig":target_config,"targetAction":target_action,"targetEvents":target_events,"debug":debug_state()})
                )
                .bytes(),
            );
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Connection for MockConnection {
        fn set_control_lines(&mut self, dtr: bool, rts: bool) -> Result<(), String> {
            // Unlike Pico, physical HID must survive serial close/app exit.
            self.context.lock().unwrap().lines.push((dtr, rts));
            Ok(())
        }
    }
    fn harness() -> (Gateway, Context) {
        let context = Arc::new(Mutex::new(Mock {
            state: state(),
            ports: vec![info(PATH)],
            writes: Vec::new(),
            opened: Vec::new(),
            lines: Vec::new(),
            fragment: 4096,
            read_stall_once: None,
            stale: false,
            timeout: None,
            malformed: false,
            oversized: false,
            drop_apply_ack: false,
            fail_apply: false,
            keep_pending: false,
            swap_identity: false,
            restart_on_register: false,
            new_path: None,
            config_read_failures: 0,
            approval_config: None,
            approval_active_name: None,
            approval_outer_error: None,
            config_route_not_ready: 0,
            config_restart: false,
            drop_config_ack: false,
            disconnect_config_read_once: false,
            disconnect_config_snapshot: false,
            reject_old_path: false,
            lifecycle_action: None,
            drop_lifecycle_ack: false,
            fail_lifecycle: false,
            disconnect_snapshot_once: false,
            forget_race: false,
            action_enabled: false,
            drop_standalone_invoke_ack: false,
            action_error: None,
            action_replies: VecDeque::new(),
            action_outer_error: None,
        }));
        (
            Gateway::new(
                Box::new(MockFactory(context.clone())),
                timing(),
                Arc::new(AtomicBool::new(false)),
            ),
            context,
        )
    }
    fn automatic_harness() -> (Gateway, Context) {
        let (gateway, context) = harness();
        context.lock().unwrap().state = automatic_state();
        (gateway, context)
    }

    #[test]
    fn recovery_wait_uses_deadline_and_shutdown_signal_wakes_it() {
        let (gateway, _) = harness();
        let cancel = gateway.cancel.clone();
        let waiting = thread::current();
        let shutdown = thread::spawn(move || {
            thread::sleep(Duration::from_millis(10));
            cancel.store(true, Ordering::Release);
            waiting.unpark();
        });

        let started = Instant::now();
        assert_eq!(gateway.sleep(Duration::from_secs(2)).unwrap_err(), CLOSED);
        assert!(started.elapsed() < Duration::from_millis(500));
        shutdown.join().unwrap();
    }

    #[test]
    fn pico_debug_requests_are_bounded_correlated_and_share_events_and_actions() {
        let (mut gateway, context) = harness();
        gateway.role = Role::PicoDebug;
        {
            let mut mock = context.lock().unwrap();
            mock.state = pico_state();
            mock.ports[0].serial_number = Some("OSG-PICO-0123456789abcdef".into());
            mock.ports[0].vendor_id = Some("cafe".into());
            mock.ports[0].product_id = Some("4010".into());
        }
        let port = gateway.ports().unwrap().pop().unwrap();
        gateway.connection = Some(GatewayConnection::RequestReply(gateway.factory.open(&port, gateway.timing.poll).unwrap()));
        gateway.exchange("snapshot", gateway.timing.command).unwrap();
        let connected = json!({"state":gateway.state});
        assert_eq!(connected["state"]["debug"]["devices"][0]["id"], MODULE);
        assert_eq!(connected["state"]["modules"][0]["name"], "Radio panel");
        assert_eq!(
            connected["state"]["modules"][0]["settings"]["label"],
            "Radio panel"
        );
        assert_eq!(connected["state"]["modules"][0]["kind"], "panel");
        assert_eq!(
            request(&mut gateway, "debug_describe", json!({}))["ok"],
            true
        );
        assert_eq!(
            request(&mut gateway, "debug_describe", json!({"moduleId":MODULE}))["ok"],
            true
        );
        for (operation, args) in [
            ("contact", json!([151, 1])),
            ("axis", json!([7, 4095])),
            ("turn", json!([7, -32])),
            ("hat", json!([3, -1])),
            ("selector", json!([7, 2])),
            ("online", json!([0])),
            ("direct", json!([1])),
            ("expansion", json!([7, 1])),
            ("neutral", json!([])),
            ("reboot", json!([])),
        ] {
            let reply = request(
                &mut gateway,
                "debug_invoke",
                json!({"moduleId":MODULE,"boot":100,"debugOperation":operation,"debugArgs":args}),
            );
            assert_eq!(reply["ok"], true, "{operation}: {reply}");
        }
        assert_eq!(
            request(
                &mut gateway,
                "debug_invoke",
                json!({"debugOperation":"add","preset":"master-caution"})
            )["ok"],
            true
        );
        let writes = context.lock().unwrap().writes.len();
        for invalid in [
            json!({"moduleId":MODULE,"debugOperation":"contact","debugArgs":[152,1]}),
            json!({"moduleId":MODULE,"debugOperation":"axis","debugArgs":[0,4096]}),
            json!({"moduleId":MODULE,"debugOperation":"turn","debugArgs":[0,33]}),
            json!({"moduleId":MODULE,"debugOperation":"turn","debugArgs":[0,0]}),
            json!({"moduleId":MODULE,"debugOperation":"hat","debugArgs":[0,8]}),
            json!({"moduleId":MODULE,"debugOperation":"selector","debugArgs":[0,3]}),
            json!({"moduleId":MODULE,"debugOperation":"online","debugArgs":[2]}),
            json!({"moduleId":MODULE,"debugOperation":"neutral\nreboot"}),
            json!({"moduleId":MODULE,"debugOperation":"neutral","debugArgs":[0]}),
            json!({"moduleId":MODULE,"debugOperation":"axis","debugArgs":[0,0.5]}),
            json!({"moduleId":MODULE,"boot":101,"debugOperation":"neutral"}),
            json!({"moduleId":"bad","debugOperation":"neutral"}),
            json!({"debugOperation":"add","preset":"unknown"}),
        ] {
            assert_eq!(request(&mut gateway, "debug_invoke", invalid)["ok"], false);
        }
        assert_eq!(context.lock().unwrap().writes.len(), writes);
        assert_eq!(
            request(
                &mut gateway,
                "events_state",
                json!({"moduleId":MODULE,"boot":100})
            )["ok"],
            true
        );
        assert_eq!(
            request(&mut gateway, "action_describe", json!({"moduleId":MODULE}))["ok"],
            true
        );
        let action = request(
            &mut gateway,
            "action_invoke",
            json!({"moduleId":MODULE,"boot":100,"catalogueRevision":1,"actionId":"led.set_enabled","values":[true]}),
        );
        assert_eq!(action["ok"], true, "{action}");
        let writes = context.lock().unwrap().writes.clone();
        assert!(writes
            .iter()
            .any(|line| line.contains(&format!("65536 {MODULE} 100 contact 151 1"))));
        assert!(writes
            .iter()
            .any(|line| line.contains("- 0 add master-caution")));
        assert!(writes.iter().any(|line| line.contains(" events ")));
        assert!(writes.iter().any(|line| line.contains(" action ")));
        gateway.close();
        assert!(!context
            .lock()
            .unwrap()
            .writes
            .iter()
            .any(|line| line.contains(" stop")));
    }

    #[test]
    fn pico_debug_mcp_lease_renews_blocks_competitors_and_neutralizes_on_retirement() {
        let (mut gateway, context) = harness();
        gateway.role = Role::PicoDebug;
        {
            let mut mock = context.lock().unwrap();
            mock.state = pico_state();
            mock.ports[0].serial_number = Some("OSG-PICO-0123456789abcdef".into());
            mock.ports[0].vendor_id = Some("cafe".into());
            mock.ports[0].product_id = Some("4010".into());
        }
        let port = gateway.ports().unwrap().pop().unwrap();
        gateway.connection = Some(GatewayConnection::RequestReply(
            gateway.factory.open(&port, gateway.timing.poll).unwrap(),
        ));
        gateway.exchange("snapshot", gateway.timing.command).unwrap();

        let mut input = json!({"moduleId":MODULE,"boot":100,"debugOperation":"axis","debugArgs":[0,2048],"_mcpDebugGeneration":7});
        assert_eq!(request(&mut gateway, "debug_invoke", input.clone())["ok"], true);
        assert!(gateway.debug_input_leases[MODULE].owned_by(CLIENT, 7));
        let original_expiry = gateway.debug_input_leases[MODULE].expires;
        let writes = context.lock().unwrap().writes.len();
        input["debugOperation"] = json!("keepalive");
        input["debugArgs"] = json!([]);
        assert_eq!(request(&mut gateway, "debug_invoke", input.clone())["ok"], true);
        assert_eq!(context.lock().unwrap().writes.len(), writes, "keepalive is local only");
        assert!(gateway.debug_input_leases[MODULE].expires > original_expiry);
        let kept_expiry = gateway.debug_input_leases[MODULE].expires;
        assert_eq!(request(&mut gateway, "debug_describe", json!({"moduleId":MODULE}))["ok"], true);
        assert_eq!(context.lock().unwrap().writes.len(), writes + 1);
        assert_eq!(gateway.debug_input_leases[MODULE].expires, kept_expiry, "describe does not renew ownership");

        input["clientId"] = json!("cockpit-client-competitor");
        input["command"] = json!("debug_invoke");
        input["debugOperation"] = json!("axis");
        input["debugArgs"] = json!([0,1024]);
        let competing = gateway.request(input.clone());
        assert_eq!(competing["ok"], false);
        assert!(competing["error"].as_str().unwrap().contains("Another MCP client"));
        assert_eq!(context.lock().unwrap().writes.len(), writes + 1);
        input["clientId"] = json!(CLIENT);
        input["_mcpDebugGeneration"] = json!(8);
        let stale_generation = gateway.request(input.clone());
        assert_eq!(stale_generation["ok"], false);
        assert!(stale_generation["error"].as_str().unwrap().contains("Another MCP client"));
        assert_eq!(context.lock().unwrap().writes.len(), writes + 1);

        gateway.retire_debug_inputs(CLIENT, 6);
        assert!(gateway.debug_input_leases[MODULE].expires > Instant::now());
        gateway.retire_debug_inputs(CLIENT, 7);
        assert!(gateway.debug_input_leases[MODULE].expires <= Instant::now());
        assert!(gateway.maintain(Instant::now()));
        assert!(!gateway.debug_input_leases.contains_key(MODULE));
        assert!(context.lock().unwrap().writes.iter().any(|line| {
            line.contains(&format!("debug ")) && line.contains(&format!("{MODULE} 100 neutral"))
        }));

        input["clientId"] = json!(CLIENT);
        input["debugOperation"] = json!("axis");
        input["debugArgs"] = json!([0,1024]);
        input["_mcpDebugGeneration"] = json!(8);
        assert_eq!(gateway.request(input)["ok"], true);
        gateway.retire_debug_inputs(CLIENT, 7);
        assert!(gateway.debug_input_leases[MODULE].expires > Instant::now());
    }

    #[test]
    fn routed_input_events_keep_short_press_order_without_hid_ownership() {
        let (mut gateway, context) = automatic_harness();
        context.lock().unwrap().state["modules"][0]["boot"] = json!(100);
        assert_eq!(
            request(&mut gateway, "connect", json!({"port":PATH}))["ok"],
            true
        );
        assert_eq!(
            request(&mut gateway, "disable", json!({"moduleId":MODULE}))["ok"],
            true
        );
        let baseline = request(
            &mut gateway,
            "events_state",
            json!({"moduleId":MODULE,"boot":100}),
        );
        assert_eq!(baseline["ok"], true, "{baseline}");
        assert_eq!(baseline["state"]["moduleEvents"][MODULE]["head"], 2);
        let read = request(
            &mut gateway,
            "events_read",
            json!({"moduleId":MODULE,"boot":100,"stream":1,"after":0}),
        );
        assert_eq!(read["ok"], true, "{read}");
        assert_eq!(
            read["state"]["moduleEvents"][MODULE]["events"][0]["pressed"],
            true
        );
        assert_eq!(
            read["state"]["moduleEvents"][MODULE]["events"][1]["pressed"],
            false
        );
        assert!(!context
            .lock()
            .unwrap()
            .writes
            .iter()
            .any(|line| line.contains("action ") || line.contains("config ")));
    }
    #[test]
    fn invalid_event_context_cursor_or_reply_never_becomes_a_panel_baseline() {
        let (mut gateway, context) = automatic_harness();
        context.lock().unwrap().state["modules"][0]["boot"] = json!(100);
        request(&mut gateway, "connect", json!({"port":PATH}));
        for (command, extra) in [
            ("events_state", json!({"moduleId":"bad"})),
            ("events_state", json!({"moduleId":MODULE,"boot":101})),
            (
                "events_read",
                json!({"moduleId":MODULE,"stream":0,"after":0}),
            ),
            (
                "events_read",
                json!({"moduleId":MODULE,"stream":1,"after":-1}),
            ),
        ] {
            assert_eq!(request(&mut gateway, command, extra)["ok"], false);
        }
        context.lock().unwrap().action_error = Some("eventGap");
        assert!(request(
            &mut gateway,
            "events_read",
            json!({"moduleId":MODULE,"stream":1,"after":0})
        )["error"]
            .as_str()
            .unwrap()
            .contains("eventGap"));
        context.lock().unwrap().action_error = None;
        for reply in [
            Value::Null,
            json!({"ok":false,"error":5}),
            json!({"ok":true,"schemaVersion":99}),
            json!({"ok":true,"schemaVersion":1,"stream":1,"head":0,"oldest":1,"overflow":0,"buttonCount":1,"held":[false],"encoderButtons":[]}),
        ] {
            context.lock().unwrap().action_replies.push_back(reply);
            assert_eq!(
                request(&mut gateway, "events_state", json!({"moduleId":MODULE}))["ok"],
                false
            );
        }
        context.lock().unwrap().config_restart = true;
        assert!(
            request(&mut gateway, "events_state", json!({"moduleId":MODULE}))["error"]
                .as_str()
                .unwrap()
                .contains("route changed")
        );
    }

    fn action_harness() -> (Gateway, Context) {
        let (gateway, context) = automatic_harness();
        let mut mock = context.lock().unwrap();
        mock.state["modules"][0]["boot"] = json!(100);
        mock.state["modules"][0]["enabled"] = json!(false);
        mock.state["modules"][0]["published"] = json!(false);
        mock.state["modules"][0]["descriptorIndex"] = json!(-1);
        mock.state["modules"][0]["reportId"] = Value::Null;
        mock.state["modules"][0]["profileMatch"] = json!(false);
        mock.state["modules"][0]["directUsb"] = json!(true);
        mock.state["modules"][0]["report"] = json!(NEUTRAL);
        drop(mock);
        (gateway, context)
    }
    #[test]
    fn standalone_action_invoke_rechecks_native_evidence_and_admits_before_one_write() {
        let (mut gateway, context) = action_harness();
        assert_eq!(connect(&mut gateway)["ok"],true);
        let observed = gateway.standalone_action_read(MODULE,None).unwrap();
        let mut invocation = crate::actions::StandaloneInvocation {
            expected_route_hash:observed["expectedRouteHash"].as_str().unwrap().into(),catalogue_revision:1,
            action_id:"led.set_enabled".into(),values:json!([true]),
        };
        assert_eq!(gateway.standalone_action_invoke(MODULE,&invocation,Arc::new(||Err("Authorization revoked".into()))).unwrap_err(),"Authorization revoked");
        assert!(!context.lock().unwrap().writes.iter().any(|line|line.contains(" invoke ")));
        gateway.standalone_action_read(MODULE,None).unwrap();
        invocation.values=json!(["invalid"]);
        assert!(gateway.standalone_action_invoke(MODULE,&invocation,Arc::new(||panic!("invalid arguments cannot admit"))).is_err());
        invocation.values=json!([true]);
        context.lock().unwrap().state["modules"][0]["lease"]=json!(65539);
        assert!(gateway.standalone_action_invoke(MODULE,&invocation,Arc::new(||panic!("stale cannot admit"))).unwrap_err().contains("changed"));
        assert!(!context.lock().unwrap().writes.iter().any(|line|line.contains(" invoke ")));
        let fresh=gateway.standalone_action_read(MODULE,None).unwrap();
        invocation.expected_route_hash=fresh["expectedRouteHash"].as_str().unwrap().into();
        let receipt=gateway.standalone_action_invoke(MODULE,&invocation,Arc::new(||Ok(()))).unwrap();
        assert_eq!(receipt,json!({"actionId":"led.set_enabled","values":[true],"catalogueRevision":1,"boot":100}));
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line|line.contains(" invoke ")).count(),1);
    }

    #[test]
    fn standalone_action_invoke_worker_lost_ack_is_uncertain_without_replay() {
        let (_,context)=action_harness();
        let service=Stm32Service::with_factory(Box::new(MockFactory(context.clone())),timing());
        assert_eq!(service.request(json!({"command":"connect","clientId":CLIENT,"port":PATH}))["ok"],true);
        let observed=service.standalone_action_read(MODULE,None).unwrap();
        let invocation=crate::actions::StandaloneInvocation {
            expected_route_hash:observed["expectedRouteHash"].as_str().unwrap().into(),catalogue_revision:1,
            action_id:"led.set_enabled".into(),values:json!([true]),
        };
        context.lock().unwrap().drop_standalone_invoke_ack=true;
        assert!(service.standalone_action_invoke(MODULE,&invocation,Arc::new(||Ok(()))).unwrap_err().starts_with(crate::actions::STANDALONE_OUTCOME_UNCERTAIN));
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line|line.contains(" invoke ")).count(),1);
        assert!(context.lock().unwrap().action_enabled,"effect may commit despite missing reply");
        service.shutdown();
        assert_eq!(service.standalone_action_invoke(MODULE,&invocation,Arc::new(||panic!("closed cannot admit"))).unwrap_err(),CLOSED);
    }

    #[test]
    fn standalone_action_reads_bind_route_and_revision_and_strip_private_fields() {
        let (mut gateway, context) = action_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,
            "ownership":{"schemaVersion":1,"scope":"endpoint","maxLeaseMs":5000,"secret":"hidden"},"total":1,"next":null,
            "actions":[{"id":"led.set_enabled","label":"LED","endpoint":"led","semantics":"setter","readable":true,"secret":"hidden",
                "parameters":[{"id":"enabled","label":"Enabled","type":"boolean","secret":"hidden"}]}]}));
        let discovered = gateway.standalone_action_read(MODULE, None).unwrap();
        assert_eq!(discovered["status"], "ready");
        assert_eq!(discovered["boot"], 100);
        assert_eq!(discovered["catalogueRevision"], 1);
        assert_eq!(discovered["states"][0]["values"], json!([false]));
        assert!(!discovered.to_string().contains("hidden"));
        assert!(discovered.get("route").is_none());
        let hash = discovered["expectedRouteHash"].as_str().unwrap();
        let current = gateway.standalone_action_read(MODULE, Some((hash,1))).unwrap();
        assert_eq!(current["expectedRouteHash"], hash);
        assert!(gateway.standalone_action_read(MODULE, Some((hash,2))).unwrap_err().contains("changed"));
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,
            "ownership":{"schemaVersion":1,"scope":"endpoint","maxLeaseMs":5000},"total":1,"next":null,
            "actions":[{"id":"led.set_enabled","label":"Replaced LED","endpoint":"led","semantics":"setter","readable":true,
                "parameters":[{"id":"enabled","label":"Enabled","type":"boolean"}]}]}));
        assert!(gateway.standalone_action_read(MODULE, Some((hash,1))).unwrap_err().contains("changed"));
        context.lock().unwrap().state["modules"][0]["lease"] = json!(65539);
        let count = context.lock().unwrap().writes.iter().filter(|line| line.contains(" action ")).count();
        assert!(gateway.standalone_action_read(MODULE, Some((hash,1))).unwrap_err().contains("changed"));
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line| line.contains(" action ")).count(),count);
    }

    #[test]
    fn standalone_action_discovery_preserves_explicit_unsupported_and_observation_loss() {
        let (mut gateway, context) = action_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        context.lock().unwrap().action_error = Some("unknownCommand");
        let unsupported = gateway.standalone_action_read(MODULE, None).unwrap();
        assert_eq!(unsupported["status"], "unsupported");
        assert_eq!(unsupported["actions"], json!([]));
        assert_eq!(unsupported["ownership"], Value::Null);
        context.lock().unwrap().action_error = None;
        context.lock().unwrap().timeout = Some("action".into());
        assert!(gateway.standalone_action_read(MODULE, None).is_err());
    }

    #[test]
    fn standalone_action_reads_worker_and_closed_service_fence() {
        let (_, context) = action_harness();
        let service = Stm32Service::with_factory(Box::new(MockFactory(context)), timing());
        assert_eq!(service.request(json!({"command":"connect","clientId":CLIENT,"port":PATH}))["ok"],true);
        let discovered = service.standalone_action_read(MODULE,None).unwrap();
        assert_eq!(service.standalone_action_read(MODULE,Some((discovered["expectedRouteHash"].as_str().unwrap(),1))).unwrap()["status"],"ready");
        service.shutdown();
        assert_eq!(service.standalone_action_read(MODULE,None).unwrap_err(),CLOSED);
    }

    #[test]
    fn actions_route_without_hid_or_writer_and_validate_before_sending() {
        let (mut gateway, context) = action_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        let described = request(&mut gateway, "action_describe", json!({"moduleId":MODULE}));
        assert_eq!(described["ok"], true, "{described}");
        assert_eq!(
            described["state"]["moduleActions"][MODULE]["route"],
            action_route(&gateway.state, MODULE).unwrap()
        );
        assert_eq!(
            described["state"]["moduleActions"][MODULE]["states"][0]["values"],
            json!([false])
        );
        let writes = context.lock().unwrap().writes.len();
        for extra in [
            json!({"boot":101,"catalogueRevision":1,"actionId":"led.set_enabled","values":[true]}),
            json!({"boot":100,"catalogueRevision":2,"actionId":"led.set_enabled","values":[true]}),
            json!({"boot":100,"catalogueRevision":1,"actionId":"absent","values":[true]}),
            json!({"boot":100,"catalogueRevision":1,"actionId":"led.set_enabled","values":["1"]}),
        ] {
            let mut extra = extra;
            extra["moduleId"] = json!(MODULE);
            assert_eq!(request(&mut gateway, "action_invoke", extra)["ok"], false);
            // An explicit fresh read clears validation errors without a writer.
            assert_eq!(
                request(&mut gateway, "action_state", json!({"moduleId":MODULE}))["ok"],
                true
            );
        }
        assert_eq!(
            context.lock().unwrap().writes.len(),
            writes + 4,
            "invalid invokes never reach the device"
        );
        let applied = request(
            &mut gateway,
            "action_invoke",
            json!({"moduleId":MODULE,"boot":100,"catalogueRevision":1,"actionId":"led.set_enabled","values":[true]}),
        );
        assert_eq!(applied["ok"], true, "{applied}");
        assert_eq!(
            applied["state"]["moduleActions"][MODULE]["states"][0]["values"],
            json!([true])
        );
        assert!(gateway.claims.is_empty());
        assert!(!context
            .lock()
            .unwrap()
            .writes
            .iter()
            .any(|line| line.contains(" config ") || line.contains(" save")));
    }
    #[test]
    fn action_timeout_is_uncertain_and_never_replays_invoke() {
        let (mut gateway, context) = action_harness();
        connect(&mut gateway);
        assert_eq!(
            request(&mut gateway, "action_describe", json!({"moduleId":MODULE}))["ok"],
            true
        );
        context.lock().unwrap().timeout = Some("action".into());
        let reply = request(
            &mut gateway,
            "action_invoke",
            json!({"moduleId":MODULE,"boot":100,"catalogueRevision":1,"actionId":"led.set_enabled","values":[true]}),
        );
        assert_eq!(reply["ok"], false);
        assert_eq!(
            reply["state"]["moduleActions"][MODULE]["status"],
            "uncertain"
        );
        assert!(reply["error"]
            .as_str()
            .unwrap()
            .contains("may have changed"));
        assert_eq!(
            context
                .lock()
                .unwrap()
                .writes
                .iter()
                .filter(|line| line.contains(" invoke "))
                .count(),
            1
        );
    }
    #[test]
    fn action_unsupported_is_explicit_and_cache_expires_on_route_or_boot_change() {
        let (mut gateway, context) = action_harness();
        connect(&mut gateway);
        context.lock().unwrap().action_error = Some("unknownCommand");
        let reply = request(&mut gateway, "action_describe", json!({"moduleId":MODULE}));
        assert_eq!(
            reply["state"]["moduleActions"][MODULE]["status"],
            "unsupported"
        );
        assert_eq!(reply["state"]["connected"], true);
        let mut wire = context.lock().unwrap().state.clone();
        wire["modules"][0]["boot"] = json!(101);
        gateway.accept(&wire).unwrap();
        assert!(gateway.actions.is_empty());
        context.lock().unwrap().action_error = None;
        wire["modules"][0]["boot"] = json!(100);
        gateway.accept(&wire).unwrap();
        assert_eq!(
            request(&mut gateway, "action_describe", json!({"moduleId":MODULE}))["ok"],
            true
        );
        wire["modules"][0]["lease"] = json!(65539);
        gateway.accept(&wire).unwrap();
        assert!(gateway.actions.is_empty());
    }
    #[test]
    fn legacy_configuration_rejection_means_unsupported_only_for_valid_discovery_reply() {
        let (mut gateway, context) = action_harness();
        connect(&mut gateway);
        let configuration = json!({"generation":1,"savedGeneration":1,"owner":0,"dirty":false,"pendingApply":false,"view":"active","valid":true,
            "config":{"name":"Legacy board","expanderMask":0,"buttons":[[0,0,0]],"axes":[],"hats":[],"encoders":[],"selectors":[]}});
        context.lock().unwrap().action_outer_error = Some("invalid_request");
        context
            .lock()
            .unwrap()
            .action_replies
            .push_back(configuration.clone());
        let unsupported = request(&mut gateway, "action_describe", json!({"moduleId":MODULE}));
        assert_eq!(unsupported["ok"], false);
        assert_eq!(
            unsupported["state"]["moduleActions"][MODULE]["status"],
            "unsupported"
        );
        assert_eq!(
            unsupported["state"]["connected"], true,
            "older firmware keeps its existing input connection"
        );
        let mut malformed = configuration;
        malformed["config"]["buttons"] = json!("invalid");
        context.lock().unwrap().action_replies.push_back(malformed);
        let unknown = request(&mut gateway, "action_describe", json!({"moduleId":MODULE}));
        assert_eq!(
            unknown["state"]["moduleActions"][MODULE]["status"], "error",
            "malformed legacy reply cannot claim unsupported"
        );
    }
    #[test]
    fn action_reads_retry_only_known_unready_routes() {
        let (mut gateway, context) = action_harness();
        connect(&mut gateway);
        context.lock().unwrap().config_route_not_ready = 1;
        let reply = request(&mut gateway, "action_describe", json!({"moduleId":MODULE}));
        assert_eq!(reply["ok"], true, "{reply}");
        assert_eq!(
            context
                .lock()
                .unwrap()
                .writes
                .iter()
                .filter(|line| line.contains(" describe 0"))
                .count(),
            2
        );
    }
    #[test]
    fn action_catalogue_pages_are_atomic_and_failed_callbacks_require_readback() {
        let (mut gateway, context) = action_harness();
        connect(&mut gateway);
        let descriptor = |id: &str| json!({"id":id,"label":"Run","endpoint":"output","semantics":"oneShot","readable":false,"parameters":[]});
        context.lock().unwrap().action_replies = VecDeque::from([
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":4,"total":2,"next":1,"actions":[descriptor("first")]}),
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":4,"total":2,"next":null,"actions":[descriptor("second")]}),
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":4,"states":[]}),
        ]);
        let described = request(&mut gateway, "action_describe", json!({"moduleId":MODULE}));
        assert_eq!(described["ok"], true, "{described}");
        assert_eq!(
            described["state"]["moduleActions"][MODULE]["actions"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        context.lock().unwrap().action_replies.push_back(
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":4,"id":"first","values":[]}),
        );
        assert_eq!(
            request(
                &mut gateway,
                "action_invoke",
                json!({"moduleId":MODULE,"boot":100,"catalogueRevision":4,"actionId":"first","values":[]})
            )["ok"],
            true
        );
        context.lock().unwrap().action_error = Some("failed");
        let uncertain = request(
            &mut gateway,
            "action_invoke",
            json!({"moduleId":MODULE,"boot":100,"catalogueRevision":4,"actionId":"second","values":[]}),
        );
        assert_eq!(
            uncertain["state"]["moduleActions"][MODULE]["status"],
            "uncertain"
        );
        context.lock().unwrap().action_replies = VecDeque::from([
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":4,"total":2,"next":1,"actions":[descriptor("first")]}),
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":5,"total":2,"next":null,"actions":[descriptor("second")]}),
        ]);
        let changed = request(&mut gateway, "action_describe", json!({"moduleId":MODULE}));
        assert_eq!(changed["ok"], false);
        assert!(changed["error"]
            .as_str()
            .unwrap()
            .contains("changed during discovery"));
        assert_eq!(
            changed["state"]["moduleActions"][MODULE]["catalogueRevision"], 4,
            "partial catalogue never replaces the complete cache"
        );
        context.lock().unwrap().action_replies = VecDeque::from([
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":4,"total":2,"next":1,"actions":[descriptor("first")]}),
            json!({"ok":true,"schemaVersion":1,"catalogueRevision":4,"total":2,"next":null,"actions":[descriptor("first")]}),
        ]);
        assert_eq!(
            request(&mut gateway, "action_describe", json!({"moduleId":MODULE}))["ok"],
            false
        );
    }

    #[test]
    fn buffered_reply_tolerates_scheduling_pause_but_expired_deadline_still_fails() {
        for expires in [false, true] {
            let (mut gateway, context) = automatic_harness();
            context.lock().unwrap().read_stall_once = Some(Duration::from_millis(50));
            if expires {
                gateway.timing.command = Duration::from_millis(15);
            }
            let reply = connect(&mut gateway);
            assert_eq!(reply["ok"], !expires, "{reply}");
            if expires {
                assert!(reply["error"].as_str().unwrap().contains("timed out"));
                assert!(gateway.connection.is_none());
            }
        }
    }

    #[test]
    fn approved_controller_lifecycle_binds_fresh_evidence_and_native_admission() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert!(gateway.prepare_controller_lifecycle("register", Some(MODULE)).is_err());
        assert!(gateway.prepare_controller_lifecycle("apply", None).is_err());
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["directUsb"] = json!(true);
            mock.state["modules"][0]["report"] = json!(NEUTRAL);
        }
        assert!(gateway.prepare_controller_lifecycle("disable", Some(MODULE)).is_ok());
        context.lock().unwrap().state["modules"][0]["directUsb"] = json!(false);
        let unchanged = gateway.prepare_controller_lifecycle("enable", Some(MODULE)).unwrap();
        assert!(gateway.apply_controller_lifecycle("enable", Some(MODULE), unchanged["expectedStateHash"].as_str().unwrap(), Arc::new(|| panic!("native no-op cannot write"))).is_ok());
        assert!(!context.lock().unwrap().writes.iter().any(|line| line.contains(" enable ")));
        let first = gateway.prepare_controller_lifecycle("disable", Some(MODULE)).unwrap();
        context.lock().unwrap().state["modules"][0]["configurationGeneration"] = json!(123);
        assert!(gateway.apply_controller_lifecycle("disable", Some(MODULE), first["expectedStateHash"].as_str().unwrap(), Arc::new(|| panic!("stale cannot admit"))).unwrap_err().contains("changed"));
        let fresh = gateway.prepare_controller_lifecycle("disable", Some(MODULE)).unwrap();
        let hash = fresh["expectedStateHash"].as_str().unwrap();
        assert_eq!(gateway.apply_controller_lifecycle("disable", Some(MODULE), hash, Arc::new(|| Err("Authorization revoked".into()))).unwrap_err(), "Authorization revoked");
        assert!(!context.lock().unwrap().writes.iter().any(|line| line.contains(" disable ")));
        context.lock().unwrap().drop_lifecycle_ack = true;
        let result = gateway.apply_controller_lifecycle("disable", Some(MODULE), hash, Arc::new(|| Ok(()))).unwrap();
        assert_eq!(result["modules"][0]["enabled"], false);
        assert_eq!(result["modules"][0]["published"], false);
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line| line.contains(" disable ")).count(), 1);
        let evidence = gateway.prepare_controller_lifecycle("enable", Some(MODULE)).unwrap();
        let enabled = gateway.apply_controller_lifecycle("enable", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap();
        assert_eq!(enabled["modules"][0]["published"], true);
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["profileMatch"] = json!(false);
            mock.state["modules"][0]["report"] = json!(NEUTRAL);
        }
        let evidence = gateway.prepare_controller_lifecycle("update-profile", Some(MODULE)).unwrap();
        context.lock().unwrap().state["modules"][0]["profile"]["revision"] = json!(2);
        assert!(gateway.apply_controller_lifecycle("update-profile", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| panic!("discovered profile drift cannot admit"))).unwrap_err().contains("changed"));
        let evidence = gateway.prepare_controller_lifecycle("update-profile", Some(MODULE)).unwrap();
        let updated = gateway.apply_controller_lifecycle("update-profile", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap();
        assert_eq!(updated["modules"][0]["profileMatch"], true);
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line| line.contains(" update-profile ")).count(), 1);
    }

    #[test]
    fn approved_legacy_controller_lifecycle_and_apply_verify_native_readback() {
        let (mut gateway, context) = harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert!(gateway.prepare_controller_lifecycle("disable", Some(MODULE)).is_err());
        assert!(gateway.prepare_controller_lifecycle("apply", None).is_err());
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["directUsb"] = json!(true);
            mock.state["modules"][0]["report"] = json!(NEUTRAL);
        }
        assert!(gateway.prepare_controller_lifecycle("register", Some(MODULE)).unwrap_err().contains("direct USB"));
        assert!(gateway.prepare_controller_lifecycle("unregister", Some(MODULE)).is_ok());
        context.lock().unwrap().state["modules"][0]["directUsb"] = json!(false);
        let evidence = gateway.prepare_controller_lifecycle("unregister", Some(MODULE)).unwrap();
        let removed = gateway.apply_controller_lifecycle("unregister", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap();
        assert_eq!(removed["modules"][0]["pendingSlot"], -1);
        let evidence = gateway.prepare_controller_lifecycle("register", Some(MODULE)).unwrap();
        let registered = gateway.apply_controller_lifecycle("register", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap();
        assert!(registered["modules"][0]["pendingSlot"].as_i64().unwrap() >= 0);
        stage_remove(&mut gateway);
        let first = gateway.prepare_controller_lifecycle("apply", None).unwrap();
        context.lock().unwrap().state["epoch"] = json!(131072);
        assert!(gateway.apply_controller_lifecycle("apply", None, first["expectedStateHash"].as_str().unwrap(), Arc::new(|| panic!("stale cannot admit"))).unwrap_err().contains("changed"));
        assert!(!context.lock().unwrap().writes.iter().any(|line| line.trim_end().ends_with(" apply")));
        let fresh = gateway.prepare_controller_lifecycle("apply", None).unwrap();
        context.lock().unwrap().drop_apply_ack = true;
        let applied = gateway.apply_controller_lifecycle("apply", None, fresh["expectedStateHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap();
        assert_eq!(applied["modules"][0]["activeSlot"], -1);
        assert_eq!(applied["needsApply"], false);
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line| line.trim_end().ends_with(" apply")).count(), 1);
    }

    #[test]
    fn approved_controller_lifecycle_supports_pico_automatic_contract() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        gateway.role = Role::PicoDebug;
        gateway.board.as_mut().unwrap().uid = "000000000123456789abcdef".into();
        context.lock().unwrap().state = pico_state();
        let evidence = gateway.prepare_controller_lifecycle("disable", Some(MODULE)).unwrap();
        let disabled = gateway.apply_controller_lifecycle("disable", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap();
        assert_eq!(disabled["backend"], "pico");
        assert_eq!(disabled["modules"][0]["enabled"], false);
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line| line.contains(" disable ")).count(), 1);
    }

    #[test]
    fn approved_controller_lifecycle_service_claims_uncertain_and_closed_fences() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        let evidence = gateway.prepare_controller_lifecycle("disable", Some(MODULE)).unwrap();
        let boot = gateway.state["modules"][0]["boot"].as_u64();
        gateway.claims.insert(MODULE.into(), Claim { incarnation:Arc::new(()),client:CLIENT.into(),seen:Instant::now(),node:1,lease:65537,direct_usb:false,boot });
        assert!(gateway.apply_controller_lifecycle("disable", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| panic!("claim drift cannot admit"))).unwrap_err().contains("changed"));
        gateway.claims.clear();
        context.lock().unwrap().fail_lifecycle = true;
        assert!(gateway.apply_controller_lifecycle("disable", Some(MODULE), evidence["expectedStateHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap_err().starts_with(CONTROLLER_LIFECYCLE_OUTCOME_UNCERTAIN));
        let (_, context) = automatic_harness();
        let service = Stm32Service::with_factory(Box::new(MockFactory(context.clone())), timing());
        assert_eq!(service.request(json!({"command":"connect","clientId":CLIENT,"port":PATH}))["ok"], true);
        let evidence = service.prepare_controller_lifecycle("disable", Some(MODULE)).unwrap();
        let hash = evidence["expectedStateHash"].as_str().unwrap();
        assert_eq!(service.apply_controller_lifecycle("disable", Some(MODULE), hash, Arc::new(|| Err("Authorization revoked".into()))).unwrap_err(), "Authorization revoked");
        assert_eq!(service.apply_controller_lifecycle("disable", Some(MODULE), hash, Arc::new(|| Ok(()))).unwrap()["modules"][0]["enabled"], false);
        service.shutdown();
        assert_eq!(service.prepare_controller_lifecycle("disable", Some(MODULE)).unwrap_err(), CLOSED);
        assert_eq!(service.apply_controller_lifecycle("disable", Some(MODULE), hash, Arc::new(|| panic!("closed cannot admit"))).unwrap_err(), CLOSED);
    }

    #[test]
    fn automatic_disable_enable_and_forget_are_observed_without_manual_apply() {
        let (mut gateway, context) = automatic_harness();
        let connected = connect(&mut gateway);
        assert_eq!(connected["ok"], true, "{connected}");
        let disabled = request(&mut gateway, "disable", json!({"moduleId":MODULE}));
        assert_eq!(disabled["ok"], true, "{disabled}");
        assert_eq!(disabled["state"]["modules"][0]["enabled"], false);
        assert_eq!(disabled["state"]["modules"][0]["published"], false);
        assert_eq!(
            request(&mut gateway, "status", json!({}))["state"]["modules"][0]["enabled"],
            false
        );
        let enabled = request(&mut gateway, "enable", json!({"moduleId":MODULE}));
        assert_eq!(enabled["ok"], true, "{enabled}");
        assert_eq!(enabled["state"]["modules"][0]["reportId"], 17);
        let rejected = request(&mut gateway, "forget", json!({"moduleId":MODULE}));
        assert_eq!(rejected["ok"], false);
        assert!(rejected["error"].as_str().unwrap().contains("Disconnect"));
        context.lock().unwrap().state["modules"][0]["online"] = json!(false);
        let forgotten = request(&mut gateway, "forget", json!({"moduleId":MODULE}));
        assert_eq!(forgotten["ok"], true, "{forgotten}");
        assert_eq!(forgotten["state"]["modules"], json!([]));
        let writes = &context.lock().unwrap().writes;
        assert!(writes.iter().all(|wire| !wire.contains(" apply")
            && !wire.contains(" register")
            && !wire.contains(" save")));
    }

    #[test]
    fn approved_module_forget_rechecks_roster_and_admission_before_one_write() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert!(gateway.prepare_module_forget(MODULE).is_err());
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["online"] = json!(false);
            mock.state["modules"][0]["report"] = json!(NEUTRAL);
        }
        let first = gateway.prepare_module_forget(MODULE).unwrap();
        let hash = first["expectedRosterHash"].as_str().unwrap();
        assert_eq!(hash.len(), 71);
        context.lock().unwrap().state["modules"][0]["configurationGeneration"] = json!(123);
        assert!(gateway.apply_module_forget(MODULE, hash, Arc::new(|| panic!("stale evidence cannot admit"))).unwrap_err().contains("changed"));
        let fresh = gateway.prepare_module_forget(MODULE).unwrap();
        let hash = fresh["expectedRosterHash"].as_str().unwrap();
        gateway.claims.insert(MODULE.into(), Claim { incarnation:Arc::new(()),client:CLIENT.into(),seen:Instant::now(),
            node:1,lease:65537,direct_usb:false,boot:Some(100) });
        assert!(gateway.module_forget_evidence(MODULE).unwrap_err().contains("ownership"));
        gateway.claims.clear();
        context.lock().unwrap().state["modules"][0]["directUsb"] = json!(true);
        assert!(gateway.prepare_module_forget(MODULE).unwrap_err().contains("direct USB"));
        context.lock().unwrap().state["modules"][0]["directUsb"] = json!(false);
        assert_eq!(gateway.apply_module_forget(MODULE, hash, Arc::new(|| Err("Authorization revoked".into()))).unwrap_err(), "Authorization revoked");
        assert!(!context.lock().unwrap().writes.iter().any(|line| line.contains(" forget ")));
        let result = gateway.apply_module_forget(MODULE, hash, Arc::new(|| Ok(()))).unwrap();
        assert_eq!(result["modules"], json!([]));
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line| line.contains(" forget ")).count(), 1);
    }

    #[test]
    fn approved_module_forget_lost_ack_reconciles_without_replaying() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["online"] = json!(false);
            mock.state["modules"][0]["report"] = json!(NEUTRAL);
        }
        let evidence = gateway.prepare_module_forget(MODULE).unwrap();
        context.lock().unwrap().drop_lifecycle_ack = true;
        let result = gateway.apply_module_forget(MODULE, evidence["expectedRosterHash"].as_str().unwrap(), Arc::new(|| Ok(()))).unwrap();
        assert_eq!(result["modules"], json!([]));
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line| line.contains(" forget ")).count(), 1);
    }

    #[test]
    fn approved_module_forget_service_retains_worker_admission_and_closed_fence() {
        let (_, context) = automatic_harness();
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["online"] = json!(false);
            mock.state["modules"][0]["report"] = json!(NEUTRAL);
        }
        let service = Stm32Service::with_factory(Box::new(MockFactory(context.clone())), timing());
        assert_eq!(service.request(json!({"command":"connect","clientId":CLIENT,"port":PATH}))["ok"], true);
        let evidence = service.prepare_module_forget(MODULE).unwrap();
        let hash = evidence["expectedRosterHash"].as_str().unwrap();
        assert_eq!(service.apply_module_forget(MODULE, hash, Arc::new(|| Err("Authorization revoked".into()))).unwrap_err(), "Authorization revoked");
        let removed = service.apply_module_forget(MODULE, hash, Arc::new(|| Ok(()))).unwrap();
        assert_eq!(removed["modules"], json!([]));
        service.shutdown();
        assert_eq!(service.prepare_module_forget(MODULE).unwrap_err(), CLOSED);
        assert_eq!(service.apply_module_forget(MODULE, hash, Arc::new(|| panic!("closed cannot admit"))).unwrap_err(), CLOSED);
    }

    #[test]
    fn lost_automatic_mutation_ack_recovers_same_uid_changed_path_without_replay() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        {
            let mut mock = context.lock().unwrap();
            mock.drop_lifecycle_ack = true;
            mock.new_path = Some("/dev/cu.usbmodemGW2".into());
        }
        let response = request(&mut gateway, "disable", json!({"moduleId":MODULE}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["state"]["port"], "/dev/cu.usbmodemGW2");
        assert_eq!(response["state"]["modules"][0]["published"], false);
        let mock = context.lock().unwrap();
        assert_eq!(
            mock.writes
                .iter()
                .filter(|wire| wire.contains(" disable "))
                .count(),
            1
        );
        assert_eq!(mock.opened.len(), 2);
    }

    #[test]
    fn spontaneous_usb_reconnect_recovers_by_uid_with_read_only_snapshots() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        {
            let mut mock = context.lock().unwrap();
            mock.disconnect_snapshot_once = true;
            mock.new_path = Some("/dev/cu.usbmodemGW3".into());
        }
        let response = request(&mut gateway, "status", json!({}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["state"]["port"], "/dev/cu.usbmodemGW3");
        assert!(context
            .lock()
            .unwrap()
            .writes
            .iter()
            .all(|wire| wire.ends_with(" snapshot\n")));
    }

    #[test]
    fn game_controller_changes_reject_a_restarted_module_before_writing() {
        let (mut gateway, context) = automatic_harness();
        context.lock().unwrap().state["modules"][0]["boot"] = json!(100);
        assert_eq!(
            request(&mut gateway, "connect", json!({"port":PATH}))["ok"],
            true
        );
        context.lock().unwrap().writes.clear();
        for command in ["enable", "disable", "forget", "update-profile"] {
            let reply = request(&mut gateway, command, json!({"moduleId":MODULE,"boot":99}));
            assert_eq!(reply["ok"], false);
            assert!(reply["error"].as_str().unwrap().contains("restarted"));
        }
        assert!(!context.lock().unwrap().writes.iter().any(|line| [
            " enable ",
            " disable ",
            " forget ",
            " update-profile "
        ]
        .iter()
        .any(|verb| line.contains(verb))));
        assert_eq!(
            request(
                &mut gateway,
                "disable",
                json!({"moduleId":MODULE,"boot":100})
            )["ok"],
            true
        );
    }
    #[test]
    fn lifecycle_failure_pending_race_and_identity_swap_never_replay_mutations() {
        for scenario in ["flash", "pending", "race", "identity", "lost_no_commit"] {
            let (mut gateway, context) = automatic_harness();
            assert_eq!(connect(&mut gateway)["ok"], true);
            let action = if scenario == "race" {
                "forget"
            } else {
                "disable"
            };
            {
                let mut mock = context.lock().unwrap();
                match scenario {
                    "flash" => mock.fail_lifecycle = true,
                    "pending" => mock.keep_pending = true,
                    "race" => {
                        mock.state["modules"][0]["online"] = json!(false);
                        mock.state["modules"][0]["report"] = json!(NEUTRAL);
                        mock.forget_race = true;
                    }
                    "identity" => {
                        mock.swap_identity = true;
                        mock.drop_lifecycle_ack = true;
                    }
                    "lost_no_commit" => mock.timeout = Some(action.into()),
                    _ => unreachable!(),
                }
            }
            let response = request(&mut gateway, action, json!({"moduleId":MODULE}));
            assert_eq!(response["ok"], false, "{scenario}: {response}");
            assert_eq!(
                context
                    .lock()
                    .unwrap()
                    .writes
                    .iter()
                    .filter(|wire| wire.contains(&format!(" {action} ")))
                    .count(),
                1
            );
            if scenario == "flash" {
                assert_eq!(response["state"]["modules"][0]["published"], true);
            }
            if scenario == "identity" {
                assert_eq!(response["state"]["connected"], false);
                assert_eq!(response["state"]["gatewaySerial"], UID);
            }
            if scenario == "race" {
                assert_eq!(response["state"]["modules"][0]["online"], true);
            }
        }
    }

    #[test]
    fn automatic_gateways_reject_old_manual_commands_and_legacy_gateways_reject_new_lifecycle() {
        let (mut gateway, context) = automatic_harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        for command in ["register", "unregister", "save", "apply", "reconnect"] {
            assert_eq!(
                request(&mut gateway, command, json!({"moduleId":MODULE}))["ok"],
                false
            );
        }
        assert_eq!(context.lock().unwrap().writes.len(), 1);
        let (mut gateway, context) = harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert_eq!(
            request(&mut gateway, "disable", json!({"moduleId":MODULE}))["ok"],
            false
        );
        assert_eq!(context.lock().unwrap().writes.len(), 1);
    }
    #[test]
    fn configuration_activation_retries_readback_after_lease_renewal_without_repeating_save() {
        let (mut gateway, context) = harness();
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["boot"] = json!(100);
            mock.state["modules"][0]["configurationGeneration"] = json!(1);
            mock.config_read_failures = 1;
        }
        assert_eq!(connect(&mut gateway)["ok"], true);
        gateway
            .config_commit(MODULE, "apply_save 17", None, true)
            .unwrap();
        assert_eq!(gateway.configs[MODULE]["config"]["name"], "Saved pedals");
        assert_eq!(gateway.configs[MODULE]["pendingApply"], false);
        let mock = context.lock().unwrap();
        assert_eq!(
            mock.writes
                .iter()
                .filter(|wire| wire.contains("apply_save"))
                .count(),
            1
        );
        assert_eq!(
            mock.writes
                .iter()
                .filter(|wire| wire.contains("get_active"))
                .count(),
            2
        );
    }
    #[test]
    fn configuration_activation_rejects_a_reboot_during_readback_without_repeating_save() {
        let (mut gateway, context) = harness();
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["boot"] = json!(100);
            mock.config_read_failures = 1;
            mock.config_restart = true;
        }
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert!(gateway
            .config_commit(MODULE, "apply_save 17", None, true)
            .unwrap_err()
            .contains("Module restarted"));
        let mock = context.lock().unwrap();
        assert_eq!(
            mock.writes
                .iter()
                .filter(|wire| wire.contains("apply_save"))
                .count(),
            1
        );
        assert_eq!(
            mock.writes
                .iter()
                .filter(|wire| wire.contains("get_active"))
                .count(),
            1
        );
    }
    #[test]
    fn automatic_configuration_reconciles_changed_cdc_path_without_repeating_commit() {
        for scenario in [
            "lost_commit_ack",
            "lost_activation_snapshot",
            "lost_readback",
        ] {
            let (mut gateway, context) = automatic_harness();
            {
                let mut mock = context.lock().unwrap();
                mock.state["modules"][0]["boot"] = json!(100);
                mock.new_path = Some("/dev/cu.usbmodemAuto2".into());
                mock.reject_old_path = true;
                match scenario {
                    "lost_commit_ack" => mock.drop_config_ack = true,
                    "lost_activation_snapshot" => mock.disconnect_config_snapshot = true,
                    "lost_readback" => mock.disconnect_config_read_once = true,
                    _ => unreachable!(),
                }
            }
            assert_eq!(connect(&mut gateway)["ok"], true);
            gateway
                .config_commit(MODULE, "apply_save 17", None, true)
                .unwrap_or_else(|error| panic!("{scenario}: {error}"));
            assert_eq!(gateway.state["port"], "/dev/cu.usbmodemAuto2", "{scenario}");
            assert_eq!(gateway.configs[MODULE]["config"]["name"], "Saved pedals");
            assert_eq!(gateway.configs[MODULE]["pendingApply"], false);
            let mock = context.lock().unwrap();
            assert_eq!(
                mock.writes
                    .iter()
                    .filter(|wire| wire.contains("apply_save"))
                    .count(),
                1,
                "{scenario}"
            );
            assert_eq!(mock.opened, [PATH, "/dev/cu.usbmodemAuto2"], "{scenario}");
        }
    }

    #[test]
    fn automatic_read_recovers_changed_path_but_ambiguous_commit_rejects_new_module_boot() {
        let (mut gateway, context) = automatic_harness();
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["boot"] = json!(100);
            mock.new_path = Some("/dev/cu.usbmodemAuto2".into());
            mock.reject_old_path = true;
            mock.disconnect_config_read_once = true;
            mock.config_read_failures = 1;
        }
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert_eq!(
            request(&mut gateway, "config_read", json!({"moduleId":MODULE}))["ok"],
            true
        );
        assert_eq!(gateway.state["port"], "/dev/cu.usbmodemAuto2");
        let (mut gateway, context) = automatic_harness();
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["boot"] = json!(100);
            mock.drop_config_ack = true;
            mock.config_restart = true;
            mock.new_path = Some("/dev/cu.usbmodemAuto2".into());
            mock.reject_old_path = true;
        }
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert!(gateway
            .config_commit(MODULE, "apply_save 17", None, true)
            .unwrap_err()
            .contains("Module restarted"));
        assert_eq!(
            context
                .lock()
                .unwrap()
                .writes
                .iter()
                .filter(|wire| wire.contains("apply_save"))
                .count(),
            1
        );
    }

    #[test]
    fn automatic_configuration_waits_for_new_can_route_only_on_reads() {
        let (mut gateway, context) = automatic_harness();
        context.lock().unwrap().state["modules"][0]["boot"] = json!(100);
        assert_eq!(connect(&mut gateway)["ok"], true);
        context.lock().unwrap().config_route_not_ready = 2;
        assert_eq!(
            request(&mut gateway, "config_read", json!({"moduleId":MODULE}))["ok"],
            true
        );
        assert_eq!(context.lock().unwrap().opened, [PATH]);
        assert_eq!(
            context
                .lock()
                .unwrap()
                .writes
                .iter()
                .filter(|wire| wire.contains("get_active"))
                .count(),
            3
        );
        context.lock().unwrap().config_route_not_ready = 1;
        assert_eq!(
            gateway
                .config_commit(MODULE, "apply_save 17", None, true)
                .unwrap_err(),
            CONFIG_ROUTE_NOT_READY
        );
        assert_eq!(
            context
                .lock()
                .unwrap()
                .writes
                .iter()
                .filter(|wire| wire.contains("apply_save"))
                .count(),
            1
        );
        context.lock().unwrap().config_route_not_ready = 1000;
        gateway.timing.command = Duration::from_millis(15);
        gateway.timing.reconnect = Duration::from_millis(45);
        let started = Instant::now();
        assert_eq!(
            gateway.read_active(MODULE, None).unwrap_err(),
            CONFIG_ROUTE_NOT_READY
        );
        assert!(started.elapsed() < Duration::from_millis(150));
        assert!(
            context.lock().unwrap().config_route_not_ready > 0,
            "A permanently unavailable route must remain bounded"
        );
    }

    #[test]
    fn automatic_claim_waits_for_can_route_before_sending_one_claim() {
        let (mut gateway, context) = automatic_harness();
        context.lock().unwrap().state["modules"][0]["boot"] = json!(100);
        assert_eq!(connect(&mut gateway)["ok"], true);
        context.lock().unwrap().config_route_not_ready = 2;
        let response = request(&mut gateway, "claim", json!({"moduleId":MODULE}));
        assert_eq!(response["ok"], true, "{response}");
        assert_eq!(response["state"]["claimedModules"], json!([MODULE]));
        let mock = context.lock().unwrap();
        assert_eq!(
            mock.writes
                .iter()
                .filter(|wire| wire.contains("get_active"))
                .count(),
            3
        );
        assert_eq!(
            mock.writes
                .iter()
                .filter(|wire| wire.contains(" claim "))
                .count(),
            1
        );
    }
    #[test]
    fn direct_usb_preference_rejects_new_can_claim_but_keeps_a_fresh_pinned_writer() {
        let (mut gateway, context) = automatic_harness();
        context.lock().unwrap().state["modules"][0]["boot"] = json!(100);
        assert_eq!(connect(&mut gateway)["ok"], true);
        context.lock().unwrap().writes.clear();
        let preferred = json!({"moduleId":MODULE,"_directUsbPreferred":true});
        let rejected = request(&mut gateway,"claim",preferred.clone());
        assert_eq!(rejected["ok"],false);
        assert!(rejected["error"].as_str().unwrap().contains("Direct USB configuration"));
        assert!(context.lock().unwrap().writes.is_empty(),"a new preferred-USB claim must not touch CAN ownership");
        assert_eq!(request(&mut gateway,"claim",json!({"moduleId":MODULE}))["ok"],true);
        let pinned = (gateway.claims[MODULE].node,gateway.claims[MODULE].lease,gateway.claims[MODULE].boot);
        context.lock().unwrap().writes.clear();
        let renewed = request(&mut gateway,"claim",preferred.clone());
        assert_eq!(renewed["ok"],true,"{renewed}");
        assert_eq!(gateway.claims[MODULE].node,pinned.0);
        assert_eq!(gateway.claims[MODULE].lease,pinned.1);
        assert_eq!(gateway.claims[MODULE].boot,pinned.2);
        let wire = context.lock().unwrap().writes.clone();
        assert_eq!(wire.iter().filter(|line|line.contains(" claim ")).count(),1);
        assert!(wire.iter().all(|line|!line.contains(" release ") && !line.contains(" discard ") && !line.contains(" apply ")));
        context.lock().unwrap().state["modules"][0]["lease"] = json!(65538);
        context.lock().unwrap().writes.clear();
        let expired = request(&mut gateway,"claim",preferred);
        assert_eq!(expired["ok"],false);
        assert!(gateway.claims.is_empty());
        assert!(!context.lock().unwrap().writes.iter().any(|line|line.contains(" claim ")),"a stale pinned claim must not be silently recreated on CAN");
    }
    #[test]
    fn actual_configuration_pins_track_claim_release_route_invalidation_and_expiry_privately() {
        let (_,context) = automatic_harness();
        context.lock().unwrap().state["modules"][0]["boot"] = json!(100);
        let mut timing = timing();
        timing.heartbeat = Duration::from_secs(60);
        let service = Stm32Service::with_factory(Box::new(MockFactory(context.clone())),timing);
        assert_eq!(service.request(json!({"command":"connect","port":PATH,"clientId":CLIENT}))["ok"],true);
        let claim = json!({"command":"claim","moduleId":MODULE,"clientId":CLIENT});
        assert_eq!(service.request(claim.clone())["ok"],true);
        let pins = service.configuration_claims();
        assert_eq!(pins.len(),1);
        assert_eq!(pins[0].module_id,MODULE);
        assert_eq!(pins[0].client_id,CLIENT);
        assert_eq!(pins[0].boot,100);
        assert_eq!(service.cached_state()["claimedModules"],json!([]),"private ownership must not rely on a caller-specific inventory field");
        assert!(service.cached_state().get("configurationClaims").is_none());
        service.configuration_claims.lock().unwrap()[0].0 = Instant::now() - Duration::from_millis(1);
        assert!(service.configuration_claims().is_empty(),"expired mirrors cannot pin a dead host session");
        assert_eq!(service.request(claim.clone())["ok"],true);
        assert_eq!(service.configuration_claims().len(),1);
        let released = service.request(json!({"command":"release","moduleId":MODULE,"clientId":CLIENT}));
        assert_eq!(released["ok"],true,"{released}");
        assert!(service.configuration_claims().is_empty());
        assert_eq!(service.request(claim)["ok"],true);
        context.lock().unwrap().state["modules"][0]["boot"] = json!(101);
        assert_eq!(service.request(json!({"command":"status","clientId":CLIENT}))["ok"],true);
        assert!(service.configuration_claims().is_empty(),"a restarted module invalidates its pinned writer");
        service.shutdown();
        assert!(service.configuration_claims().is_empty());
    }
    #[test]
    fn cached_configuration_survives_usb_reconnect_but_expires_on_same_boot_generation_change() {
        let (mut gateway, _) = harness();
        let mut wire = state();
        wire["modules"][0]["boot"] = json!(100);
        wire["modules"][0]["configurationGeneration"] = json!(5);
        gateway.accept(&wire).unwrap();
        let cached = json!({"view":"active","dirty":false,"config":{"name":"Current controller"}});
        gateway.configs.insert(MODULE.into(), cached.clone());
        gateway
            .active_configs
            .insert(MODULE.into(), (100, Some(5), cached.clone()));
        gateway.close();
        gateway.accept(&wire).unwrap();
        assert_eq!(
            gateway.decorated(Some(CLIENT))["modules"][0]["name"],
            "Current controller"
        );
        gateway.configs.insert(MODULE.into(), cached);
        let route = action_route(&gateway.state, MODULE).unwrap();
        gateway.actions.insert(MODULE.into(), ActionCache { route: route.clone(), value: json!({"status":"ready"}) });
        gateway.events.insert(MODULE.into(), ActionCache { route, value: json!({"ok":true}) });
        gateway.accept(&wire).unwrap();
        assert!(!gateway.actions.is_empty());
        assert!(!gateway.events.is_empty());
        wire["modules"][0]["configurationGeneration"] = json!(6);
        gateway.accept(&wire).unwrap();
        assert!(gateway.configs.is_empty());
        assert!(gateway.active_configs.is_empty());
        assert!(gateway.actions.is_empty());
        assert!(gateway.events.is_empty());
        assert!(gateway.decorated(Some(CLIENT))["moduleConfigs"][MODULE].is_null());
        assert_eq!(gateway.state["modules"][0]["boot"], 100);
        wire["modules"][0]["configurationGeneration"] = json!(u64::from(u32::MAX) + 1);
        assert!(gateway.accept(&wire).is_err());
    }
    fn request(gateway: &mut Gateway, command: &str, mut value: Value) -> Value {
        value["command"] = json!(command);
        value["clientId"] = json!(CLIENT);
        gateway.request(value)
    }
    fn connect(gateway: &mut Gateway) -> Value {
        request(gateway, "connect", json!({"port":PATH}))
    }
    fn stage_remove(gateway: &mut Gateway) {
        assert_eq!(
            request(gateway, "remove", json!({"moduleId":MODULE}))["ok"],
            true
        );
    }

    #[test]
    fn discovery_uses_usb_role_metadata_deduplicates_and_never_opens_unknown_ports() {
        let (mut gateway, context) = harness();
        let mut generic = info("/dev/cu.usbmodemMODULE");
        generic.friendly_name = Some("Generic device".into());
        let mut alien = info("/dev/cu.usbmodemOTHER");
        alien.manufacturer = Some("Other vendor".into());
        context.lock().unwrap().ports.extend([
            info("/dev/tty.usbmodemGW1"),
            generic,
            alien,
            info("/tmp/file"),
        ]);
        let result = request(&mut gateway, "ports", json!({}));
        assert_eq!(result["ok"], true);
        assert_eq!(result["state"]["ports"].as_array().unwrap().len(), 1);
        assert!(context.lock().unwrap().opened.is_empty());
        assert_eq!(
            request(&mut gateway, "connect", json!({"port":"/tmp/file"}))["ok"],
            false
        );
        assert!(context.lock().unwrap().opened.is_empty());
        let result = connect(&mut gateway);
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["state"]["running"], true);
        assert_eq!(context.lock().unwrap().writes.len(), 1);
        assert!(context.lock().unwrap().writes[0].ends_with(" snapshot\n"));
    }

    #[test]
    fn scoped_connection_rejects_port_and_handshake_identity_mismatches() {
        let (mut gateway, context) = harness();
        let wrong = "abcdefabcdefabcdefabcdef";
        assert_eq!(
            request(
                &mut gateway,
                "connect",
                json!({"port":PATH,"gatewayId":format!("stm32:{wrong}")})
            )["ok"],
            false
        );
        assert!(context.lock().unwrap().opened.is_empty());
        context.lock().unwrap().state["identity"] = json!(wrong);
        assert_eq!(
            request(
                &mut gateway,
                "connect",
                json!({"port":PATH,"gatewayId":format!("stm32:{UID}")})
            )["ok"],
            false
        );
        assert_eq!(context.lock().unwrap().writes.len(), 1);
        assert!(context.lock().unwrap().writes[0].ends_with(" snapshot\n"));
        assert_eq!(context.lock().unwrap().lines.last(), Some(&(false, false)));
    }
    #[test]
    fn fragmented_stale_frames_cannot_replace_inventory() {
        let (mut gateway, context) = harness();
        context.lock().unwrap().fragment = 7;
        context.lock().unwrap().stale = true;
        let result = connect(&mut gateway);
        assert_eq!(result["ok"], true, "{result}");
        assert_eq!(result["state"]["gatewaySerial"], UID);
        assert_eq!(result["state"]["modules"][0]["id"], MODULE);
    }
    #[test]
    fn registry_mutations_use_epoch_and_rejected_old_epoch_refreshes_inventory() {
        let (mut gateway, context) = harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        stage_remove(&mut gateway);
        assert_eq!(
            context.lock().unwrap().writes[1].splitn(3, ' ').nth(2),
            Some(format!("65536 unregister {MODULE}\n").as_str())
        );
        context.lock().unwrap().restart_on_register = true;
        let result = request(&mut gateway, "register", json!({"moduleId":MODULE}));
        assert_eq!(result["ok"], false);
        assert_eq!(result["state"]["epoch"], 131072);
        assert_eq!(result["state"]["connected"], true);
        assert_eq!(result["state"]["modules"][0]["pendingSlot"], -1);
        assert_eq!(
            request(&mut gateway, "register", json!({"moduleId":MODULE}))["ok"],
            true
        );
        assert_eq!(
            context.lock().unwrap().writes[3].splitn(3, ' ').nth(2),
            Some(format!("131072 register {MODULE}\n").as_str())
        );
    }
    #[test]
    fn apply_reconnects_by_uid_to_new_path_and_never_repeats_lost_ack() {
        for lost_ack in [false, true] {
            let (mut gateway, context) = harness();
            assert_eq!(connect(&mut gateway)["ok"], true);
            stage_remove(&mut gateway);
            {
                let mut mock = context.lock().unwrap();
                mock.drop_apply_ack = lost_ack;
                mock.new_path = Some("/dev/cu.usbmodemGW2".into());
            }
            let result = request(&mut gateway, "apply", json!({}));
            assert_eq!(result["ok"], true, "{result}");
            assert_eq!(result["state"]["port"], "/dev/cu.usbmodemGW2");
            assert_eq!(result["state"]["modules"][0]["activeSlot"], -1);
            assert_eq!(result["state"]["needsReconnect"], false);
            assert_eq!(
                context
                    .lock()
                    .unwrap()
                    .writes
                    .iter()
                    .filter(|line| line.trim_end().ends_with(" apply"))
                    .count(),
                1
            );
            assert_eq!(context.lock().unwrap().opened.len(), 2);
        }
    }
    #[test]
    fn apply_flash_failure_and_ambiguous_pending_layout_require_review() {
        let (mut gateway, context) = harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        stage_remove(&mut gateway);
        context.lock().unwrap().fail_apply = true;
        let result = request(&mut gateway, "apply", json!({}));
        assert_eq!(result["ok"], false);
        assert_eq!(result["state"]["connected"], true);
        assert_eq!(result["state"]["modules"][0]["activeSlot"], 0);
        assert_eq!(context.lock().unwrap().opened.len(), 1);
        context.lock().unwrap().fail_apply = false;
        context.lock().unwrap().keep_pending = true;
        let result = request(&mut gateway, "apply", json!({}));
        assert_eq!(result["ok"], false);
        assert!(result["error"].as_str().unwrap().contains("still pending"));
        assert_eq!(result["state"]["needsApply"], true);
    }
    #[test]
    fn malformed_oversized_and_timeout_responses_close_without_stopping_hardware_hid() {
        for failure in ["malformed", "oversized", "timeout", "identity"] {
            let (mut gateway, context) = harness();
            assert_eq!(connect(&mut gateway)["ok"], true);
            {
                let mut mock = context.lock().unwrap();
                match failure {
                    "malformed" => mock.malformed = true,
                    "oversized" => mock.oversized = true,
                    "timeout" => mock.timeout = Some("snapshot".into()),
                    "identity" => mock.state["identity"] = json!("99992233445566778899aabb"),
                    _ => unreachable!(),
                }
            }
            let result = request(&mut gateway, "status", json!({}));
            assert_eq!(result["ok"], false, "{failure}: {result}");
            assert_eq!(result["state"]["connected"], false);
            assert_eq!(result["state"]["modules"][0]["buttons"], json!([]));
            assert_eq!(result["state"]["modules"][0]["axes"], json!([0, 32768]));
            assert_eq!(result["state"]["modules"][0]["hats"], json!([8, 8, 8]));
            assert_eq!(context.lock().unwrap().state["running"], true);
            assert!(context.lock().unwrap().lines.contains(&(false, false)));
            assert!(context
                .lock()
                .unwrap()
                .writes
                .iter()
                .all(|wire| !wire.contains("stop")));
        }
    }
    #[test]
    fn incompatible_identity_after_apply_cannot_take_over_and_apply_is_not_replayed() {
        let (mut gateway, context) = harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        stage_remove(&mut gateway);
        context.lock().unwrap().swap_identity = true;
        let result = request(&mut gateway, "apply", json!({}));
        assert_eq!(result["ok"], false);
        assert_eq!(result["state"]["connected"], false);
        assert_eq!(result["state"]["gatewaySerial"], UID);
        assert_eq!(
            context
                .lock()
                .unwrap()
                .writes
                .iter()
                .filter(|wire| wire.trim_end().ends_with(" apply"))
                .count(),
            1
        );
    }
    #[test]
    fn setup_claims_gate_registry_and_route_epoch_or_ui_loss_releases_access() {
        let (mut gateway, context) = harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        assert_eq!(
            request(&mut gateway, "claim", json!({"moduleId":MODULE}))["ok"],
            true
        );
        assert_eq!(
            request(&mut gateway, "remove", json!({"moduleId":MODULE}))["ok"],
            false
        );
        let mut other = json!({"command":"claim","moduleId":MODULE,"clientId":"other-client-0001"});
        assert_eq!(gateway.request(other.clone())["ok"], false);
        context.lock().unwrap().state["epoch"] = json!(131072);
        assert_eq!(
            request(&mut gateway, "status", json!({}))["state"]["claimedModules"],
            json!([])
        );
        assert_eq!(
            request(&mut gateway, "claim", json!({"moduleId":MODULE}))["ok"],
            true
        );
        context.lock().unwrap().state["modules"][0]["lease"] = json!(131074);
        let result = request(&mut gateway, "status", json!({}));
        assert_eq!(result["state"]["claimedModules"], json!([]));
        assert_eq!(result["state"]["connected"], true);
        assert_eq!(
            request(&mut gateway, "claim", json!({"moduleId":MODULE}))["ok"],
            true
        );
        {
            let mut mock = context.lock().unwrap();
            mock.state["modules"][0]["online"] = json!(false);
            mock.state["modules"][0]["report"] = json!(NEUTRAL);
        }
        let result = request(&mut gateway, "status", json!({}));
        assert_eq!(result["state"]["claimedModules"], json!([]));
        assert_eq!(result["state"]["connected"], true);
        context.lock().unwrap().state["modules"][0]["online"] = json!(true);
        other["command"] = json!("claim");
        assert_eq!(gateway.request(other)["ok"], true);
        gateway.maintain(Instant::now() - gateway.timing.ui_timeout - Duration::from_millis(1));
        assert!(gateway.connection.is_none());
        assert!(gateway.claims.is_empty());
        assert_eq!(context.lock().unwrap().state["running"], true);
    }
    #[test]
    fn physical_adapter_rejects_simulator_mutations_without_writing_them() {
        let (mut gateway, context) = harness();
        assert_eq!(connect(&mut gateway)["ok"], true);
        for command in ["input", "presence", "add", "configure", "start", "stop"] {
            let result = request(&mut gateway, command, json!({"moduleId":MODULE}));
            assert_eq!(result["ok"], false);
            assert!(result["error"].as_str().unwrap().contains("unavailable"));
        }
        assert_eq!(context.lock().unwrap().writes.len(), 1);
        let result = request(&mut gateway, "disconnect", json!({}));
        assert_eq!(result["ok"], true);
        assert_eq!(context.lock().unwrap().state["running"], true);
    }
    #[test]
    fn service_shutdown_is_bounded_and_releases_serial_without_stop_command() {
        let (_, context) = harness();
        let service = Stm32Service::with_factory(Box::new(MockFactory(context.clone())), timing());
        let result = service.request(json!({"command":"connect","port":PATH,"clientId":CLIENT}));
        assert_eq!(result["ok"], true, "{result}");
        let start = Instant::now();
        service.shutdown();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(context.lock().unwrap().state["running"], true);
        assert_eq!(
            service.request(json!({"command":"status","clientId":CLIENT}))["ok"],
            false
        );
    }
    #[test]
    fn guarded_restoration_capability_and_release_receipt_survive_can_adapter() {
        let (mut gateway,context)=action_harness();connect(&mut gateway);
        let capability=json!({"schemaVersion":1,"scope":"endpoint","maxLeaseMs":5000,"restorePolicy":"if-unchanged"});
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"ownership":capability,"total":1,"next":null,"actions":[{"id":"led.set_enabled","label":"LED","endpoint":"led","semantics":"setter","readable":true,"parameters":[{"id":"enabled","label":"Enabled","type":"boolean"}]}]}));
        let described=request(&mut gateway,"action_describe",json!({"moduleId":MODULE}));assert_eq!(described["ok"],true,"{described}");
        let cache=&described["state"]["moduleActions"][MODULE];assert_eq!(cache["ownership"]["restorePolicy"],"if-unchanged");assert!(crate::profile_resource_ports::actions(cache).unwrap()[0].contract.supports_guarded_setter());
        let secret="00112233-4455-6677-8899-aabbccddeeff";
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"ownership":capability,"leaseId":7,"endpoint":"led","released":true,"fallbackStatus":"preserved"}));
        let released=request(&mut gateway,"action_release",json!({"moduleId":MODULE,"boot":100,"ownershipToken":secret,"leaseId":7}));assert_eq!(released["ok"],true,"{released}");
        assert_eq!(released["state"]["moduleActions"][MODULE]["lastLease"]["fallbackStatus"],"preserved");assert!(!released.to_string().contains(secret));
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line|line.contains("action")&&line.contains("release")).count(),1);
    }

    #[test]
    fn atomic_current_claim_is_capability_gated_guarded_and_tracked_by_actual_can_worker(){
        let(_,context)=action_harness();let service=Stm32Service::with_factory(Box::new(MockFactory(context.clone())),timing());assert_eq!(service.request(json!({"command":"connect","port":PATH,"clientId":CLIENT}))["ok"],true);
        let captured=json!({"schemaVersion":1,"scope":"endpoint","maxLeaseMs":5000,"restorePolicy":"if-unchanged","fallbackPolicy":"capture-at-claim"});
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"ownership":captured,"total":1,"next":null,"actions":[{"id":"led.set_enabled","label":"LED","endpoint":"led","semantics":"setter","readable":true,"parameters":[{"id":"enabled","label":"Enabled","type":"boolean"}]}]}));assert_eq!(service.request(json!({"command":"action_describe","clientId":CLIENT,"moduleId":MODULE}))["ok"],true);
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"ownership":captured,"leaseId":7,"endpoint":"led","remainingMs":5000}));
        let request=json!({"command":"action_claim_current","clientId":CLIENT,"moduleId":MODULE,"boot":100,"catalogueRevision":1,"actionId":"led.set_enabled","ownershipToken":"00112233-4455-6677-8899-aabbccddeeff","ttlMs":5000});let claimed=service.request(request.clone());assert_eq!(claimed["ok"],true,"{claimed}");assert!(service.output_activity());assert!(service.configuration_claims().is_empty());assert!(!claimed.to_string().contains("00112233-4455"));let writes=context.lock().unwrap().writes.iter().filter(|line|line.contains("action")&&line.contains("claim_current")).cloned().collect::<Vec<_>>();assert_eq!(writes.len(),1);assert!(writes[0].trim_end().ends_with("5000"));
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"ownership":captured,"leaseId":7,"endpoint":"led","released":true,"fallbackStatus":"applied"}));assert_eq!(service.request(json!({"command":"action_release","clientId":CLIENT,"moduleId":MODULE,"boot":100,"ownershipToken":"00112233-4455-6677-8899-aabbccddeeff","leaseId":7}))["ok"],true);assert!(!service.output_activity());
    }
    #[test]
    fn endpoint_lease_activity_is_cached_across_actual_can_worker_claim_release_and_uncertain_ack(){
        let(_,context)=action_harness();let service=Stm32Service::with_factory(Box::new(MockFactory(context.clone())),timing());
        assert_eq!(service.request(json!({"command":"connect","port":PATH,"clientId":CLIENT}))["ok"],true);
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"ownership":{"schemaVersion":1,"scope":"endpoint","maxLeaseMs":5000},"total":1,"next":null,"actions":[{"id":"led.set_enabled","label":"LED","endpoint":"led","semantics":"setter","readable":true,"parameters":[{"id":"enabled","label":"Enabled","type":"boolean"}]}]}));
        assert_eq!(service.request(json!({"command":"action_describe","clientId":CLIENT,"moduleId":MODULE}))["ok"],true);assert!(!service.output_activity());
        let secret="00112233-4455-6677-8899-aabbccddeeff";
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"leaseId":7,"endpoint":"led","remainingMs":5000}));
        let claim=json!({"command":"action_claim","clientId":CLIENT,"moduleId":MODULE,"boot":100,"catalogueRevision":1,"actionId":"led.set_enabled","values":[false],"ownershipToken":secret,"ttlMs":5000});
        let claimed=service.request(claim.clone());assert_eq!(claimed["ok"],true,"{claimed}");assert!(service.output_activity());assert!(service.configuration_claims().is_empty());
        let writes=context.lock().unwrap().writes.len();assert!(service.output_activity());assert_eq!(context.lock().unwrap().writes.len(),writes);
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"leaseId":7,"endpoint":"led","released":true}));
        assert_eq!(service.request(json!({"command":"action_release","clientId":CLIENT,"moduleId":MODULE,"boot":100,"ownershipToken":secret,"leaseId":7}))["ok"],true);assert!(!service.output_activity());
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"leaseId":8,"endpoint":"led","remainingMs":5001}));
        assert_eq!(service.request(claim)["ok"],false);assert!(service.output_activity(),"a malformed post-send lease ACK cannot prove idle");service.shutdown();assert!(service.output_activity(),"worker shutdown must preserve the maximum-TTL uncertainty window");
    }
    #[test]
    fn endpoint_lease_commands_are_boot_guarded_secret_and_never_retry_mutations() {
        let (mut gateway, context) = action_harness();
        connect(&mut gateway);
        assert_eq!(
            request(&mut gateway, "action_describe", json!({"moduleId":MODULE}))["ok"],
            true
        );
        let secret = "00112233-4455-6677-8899-aabbccddeeff";
        let base = json!({"moduleId":MODULE,"boot":100,"catalogueRevision":1,"actionId":"led.set_enabled","values":[false],"ownershipToken":secret,"leaseId":7,"ttlMs":5000});
        for command in ["action_claim", "action_renew", "action_release"] {
            context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"leaseId":7,"endpoint":"led","remainingMs":5000,"released":true}));
            let result = request(&mut gateway, command, base.clone());
            assert_eq!(result["ok"], true, "{result}");
            assert!(!result.to_string().contains(secret));
        }
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"id":"led.set_enabled","values":[true]}));
        let mut owned = base.clone();
        owned["values"] = json!([true]);
        assert_eq!(
            request(&mut gateway, "action_invoke_owned", owned)["ok"],
            true
        );
        context.lock().unwrap().action_replies.push_back(json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"total":1,"next":null,"ownership":[{"endpoint":"led","actionId":"led.set_enabled","owned":true,"leaseId":7,"remainingMs":4999,"fallback":[false],"fallbackStatus":"none","token":secret}]}));
        let status = request(&mut gateway, "action_ownership", json!({"moduleId":MODULE}));
        assert_eq!(status["ok"], true);
        assert!(!status.to_string().contains(secret));
        let before = context.lock().unwrap().writes.len();
        let mut invalid = base.clone();
        invalid["ownershipToken"] = json!("bad");
        assert_eq!(request(&mut gateway, "action_claim", invalid)["ok"], false);
        assert_eq!(context.lock().unwrap().writes.len(), before);
        context.lock().unwrap().action_outer_error = Some("configuration_route_not_ready");
        context
            .lock()
            .unwrap()
            .action_replies
            .push_back(json!({"ok":false,"error":"routeNotReady"}));
        assert_eq!(
            request(&mut gateway, "action_claim", base.clone())["ok"],
            false
        );
        assert_eq!(
            context.lock().unwrap().writes.len(),
            before + 1,
            "claim is never replayed even for route-not-ready"
        );
        let before = context.lock().unwrap().writes.len();
        let mut stale = base;
        stale["boot"] = json!(101);
        assert_eq!(request(&mut gateway, "action_renew", stale)["ok"], false);
        assert_eq!(context.lock().unwrap().writes.len(), before);
    }
    #[test]
    fn zero_input_inventory_remains_routable_without_a_controller() {
        let mut wire = automatic_state();
        let module = &mut wire["modules"][0];
        module["profile"] =
            json!({"buttons":0,"axes":0,"hats":0,"revision":1,"neutral":[],"axisUsage":[]});
        module["report"] = json!("");
        module["enabled"] = json!(false);
        module["published"] = json!(false);
        module["descriptorIndex"] = json!(-1);
        module["reportId"] = Value::Null;
        module["profileMatch"] = json!(false);
        module["hasInput"] = json!(false);
        let mut state = snapshot(&wire, None).unwrap();
        state["connected"] = json!(true);
        state["modules"][0]["boot"] = json!(100);
        assert_eq!(state["modules"][0]["outputOnly"], true);
        assert!(state["modules"][0]["reportId"].is_null());
        assert_eq!(state["modules"][0]["buttonCount"], 0);
        assert!(action_route(&state, MODULE).is_some());
        wire["modules"][0]["profile"]["revision"] = json!(0);
        assert!(snapshot(&wire, None).is_err());
    }
    #[test]
    fn events_unsupported_is_known_without_a_baseline_and_expires_on_configuration_change() {
        let (mut gateway, context) = action_harness();
        connect(&mut gateway);
        context.lock().unwrap().action_error = Some("unknownCommand");
        let reply = request(&mut gateway,"events_state",json!({"moduleId":MODULE,"boot":100}));
        assert_eq!(reply["ok"],true,"{reply}");
        let marker=&reply["state"]["moduleEvents"][MODULE];
        assert_eq!(marker["status"],"unsupported");
        assert!(marker.get("ok").is_none() && marker.get("held").is_none() && marker.get("head").is_none());
        assert_eq!(reply["state"]["connected"],true);
        context.lock().unwrap().action_error=None;
        let actions=request(&mut gateway,"action_describe",json!({"moduleId":MODULE,"boot":100}));
        assert_eq!(actions["state"]["moduleActions"][MODULE]["status"],"ready");
        assert_eq!(actions["state"]["moduleEvents"][MODULE]["status"],"unsupported");
        let mut wire=context.lock().unwrap().state.clone();
        wire["modules"][0]["configurationGeneration"]=json!(123);
        gateway.accept(&wire).unwrap();
        assert!(gateway.events.is_empty());
    }
    #[test]
    fn events_capability_negative_requires_exact_current_validated_discovery_reply() {
        for negative in [json!({"ok":false,"error":"invalidStream"}),json!({"ok":false,"error":"unknownCommand","held":[]}),json!({"ok":false,"error":5}),json!("unknownCommand")] {
            let (mut gateway, context)=action_harness();connect(&mut gateway);
            assert_eq!(request(&mut gateway,"events_state",json!({"moduleId":MODULE}))["ok"],true);
            context.lock().unwrap().action_replies.push_back(negative);
            assert_eq!(request(&mut gateway,"events_state",json!({"moduleId":MODULE}))["ok"],false);
            assert!(gateway.events.is_empty(),"A failed fresh read must withdraw its old baseline");
        }
        let (mut gateway, context)=action_harness();connect(&mut gateway);
        context.lock().unwrap().action_error=Some("unknownCommand");
        context.lock().unwrap().config_restart=true;
        assert_eq!(request(&mut gateway,"events_state",json!({"moduleId":MODULE}))["ok"],false);
        assert!(gateway.events.is_empty(),"A stale route cannot prove unsupported capabilities");
    }
    #[test]
    fn events_legacy_negative_needs_a_valid_settings_snapshot_and_timeouts_never_mean_unsupported() {
        let configuration=json!({"generation":1,"savedGeneration":1,"owner":0,"dirty":false,"pendingApply":false,"view":"active","valid":true,
            "config":{"name":"Older module","expanderMask":0,"buttons":[[0,0,0]],"axes":[],"hats":[],"encoders":[],"selectors":[]}});
        let (mut gateway, context)=action_harness();connect(&mut gateway);
        context.lock().unwrap().action_outer_error=Some("invalid_request");
        context.lock().unwrap().action_replies.push_back(configuration.clone());
        let result=request(&mut gateway,"events_state",json!({"moduleId":MODULE}));
        assert_eq!(result["ok"],true,"{result}");
        assert_eq!(result["state"]["moduleEvents"][MODULE]["status"],"unsupported");
        let mut malformed=configuration;malformed["config"]["buttons"]=json!("invalid");
        context.lock().unwrap().action_replies.push_back(malformed);
        assert_eq!(request(&mut gateway,"events_state",json!({"moduleId":MODULE}))["ok"],false);
        assert!(gateway.events.is_empty());
        let (mut gateway, context)=action_harness();connect(&mut gateway);
        gateway.timing.command=Duration::from_millis(5);context.lock().unwrap().timeout=Some("events".into());
        assert_eq!(request(&mut gateway,"events_state",json!({"moduleId":MODULE}))["ok"],false);
        assert!(gateway.events.is_empty());
        assert_eq!(context.lock().unwrap().writes.iter().filter(|line|line.contains(" events ")).count(),1);
    }

}
