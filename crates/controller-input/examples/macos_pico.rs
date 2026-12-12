//! Read-only host side of tests/hid-device-captures/capture-macos-pico.py.
//! No application database, mapping capture, HID writes or automatic selection.
use osg_controller_input::ControllerService;
use serde_json::{json, Value};
use std::io::{self, BufRead, Read};

fn run(service: &ControllerService, registry: &str) -> Result<(), String> {
    let list = service.request(&json!({"command":"controller_hid_list"}))?;
    let rows = list["interfaces"]
        .as_array()
        .ok_or("Missing HID inventory")?;
    let mut matching = rows.iter().filter(|row| {
        row["identity"]["registryEntryId"] == registry
            && row["backend"] == "macos-iohid"
            && row["vendorId"] == 0xcafe
            && row["productId"] == 0x4010
            && row["product"] == "OpenSimGear Pico Debug Gateway"
            && row["transport"] == "USB"
            && row["usagePage"] == 1
            && row["usage"] == 4
    });
    let row = matching
        .next()
        .ok_or("Exact Pico HID service not present")?;
    if matching.next().is_some() || row["restricted"] != false {
        return Err(format!(
            "Ambiguous or restricted Pico HID service: {} ({})",
            row["restrictionReasons"], row["failures"]
        ));
    }
    let id = row["interfaceId"].as_str().ok_or("Missing interface ID")?;
    let detail = service.request(&json!({"command":"controller_hid_inspect","interfaceId":id}))?;
    let fingerprint = detail["contractFingerprint"]
        .as_str()
        .ok_or("Missing fingerprint")?;
    println!("{}", json!({"inventory":row,"detail":detail}));

    // Only the selected interface and inspected contract can be opened.
    let mut input = io::stdin().lock();
    for _ in 0..256 {
        let mut line = String::new();
        let size = input
            .by_ref()
            .take(1025)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        if size == 0 {
            return Ok(());
        }
        if size > 1024 || !line.ends_with('\n') {
            return Err("Invalid bridge frame".into());
        }
        let mut request: Value = serde_json::from_str(&line).map_err(|e| e.to_string())?;
        match request["command"].as_str() {
            Some("controller_hid_open") => request["contractFingerprint"] = json!(fingerprint),
            Some("controller_hid_reports" | "controller_hid_close") => (),
            Some("controller_hid_get") if request["kind"] == "input" => (),
            _ => return Err("Unexpected command".into()),
        }
        request["interfaceId"] = json!(id);
        let response = match service.request(&request) {
            Ok(data) => json!({"ok":true,"data":data}),
            Err(error) => json!({"ok":false,"error":error}),
        };
        println!("{response}");
    }
    Err("Pico qualification request limit exceeded".into())
}

fn main() -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("Requires the native macOS IOHID backend".into());
    }
    let registry = std::env::args()
        .nth(1)
        .ok_or("Missing decimal IORegistry ID")?
        .parse::<u64>()
        .map_err(|e| e.to_string())?;
    let service = ControllerService::new(None, true);
    let result = run(&service, &registry.to_string());
    service.shutdown();
    result
}
