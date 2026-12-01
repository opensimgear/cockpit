use super::*;

const KEY: &str = "physical:module";

fn pinned(service: &ModuleUsbService, evidence: &Value) -> Result<Value, String> {
    service.standalone_action_read(KEY, Some((
        evidence["expectedRouteHash"].as_str().unwrap(),
        evidence["catalogueRevision"].as_u64().unwrap(),
    )))
}

#[test]
fn standalone_reads_fresh_state_and_returns_only_safe_native_evidence() {
    let (service, device) = setup();
    let route = connect(&service).route.unwrap();
    let evidence = service.standalone_action_read(KEY, None).unwrap();
    assert_eq!(evidence["status"], "ready");
    assert_eq!(evidence["boot"], route.boot);
    assert_eq!(evidence["actions"], json!([descriptor()]));
    assert_eq!(evidence["states"][0]["values"], json!([false]));
    assert!(evidence.get("route").is_none());
    assert!(evidence.get("serial").is_none());
    assert!(evidence["expectedRouteHash"].as_str().unwrap().starts_with("sha256:"));
    device.lock().unwrap().led = true;
    let current = pinned(&service, &evidence).unwrap();
    assert_eq!(current["states"][0]["values"], json!([true]));
    assert_eq!(current["expectedRouteHash"], evidence["expectedRouteHash"]);
    assert!(!device.lock().unwrap().writes.iter().any(|command|
        command.starts_with("action invoke ") || command.starts_with("action claim") || command.starts_with("config claim ")));
}

#[test]
fn standalone_rejects_changed_route_revision_ownership_and_catalogue_at_same_revision() {
    for change in 0..5 {
        let (service, device) = setup();
        connect(&service);
        let evidence = service.standalone_action_read(KEY, None).unwrap();
        match change {
            0 => device.lock().unwrap().boot += 1,
            1 => device.lock().unwrap().action_revision += 1,
            2 => device.lock().unwrap().ownership = false,
            3 => {
                let mut device = device.lock().unwrap();
                let mut response = device.header();
                let mut action = descriptor();
                action["label"] = json!("Replaced output");
                response["actions"] = json!([action]);
                response["total"] = json!(1);
                response["next"] = Value::Null;
                device.response_override = Some(("action describe ".into(), response));
            }
            _ => {
                service.request(UsbRequest::Disconnect).unwrap();
                connect(&service);
            }
        }
        let error = pinned(&service, &evidence).unwrap_err();
        assert!(error.contains("changed"), "{change}: {error}");
    }
}

#[test]
fn standalone_hash_binds_endpoint_key_and_worker_instance() {
    let (first, _) = setup();
    let (second, _) = setup();
    connect(&first);
    connect(&second);
    let evidence = first.standalone_action_read(KEY, None).unwrap();
    assert!(pinned(&second, &evidence).unwrap_err().contains("changed"));
    let other = first.standalone_action_read("physical:other", None).unwrap();
    assert_ne!(other["expectedRouteHash"], evidence["expectedRouteHash"]);
}

#[test]
fn standalone_unsupported_is_explicit_and_observation_loss_is_an_error() {
    let (service, device) = setup();
    connect(&service);
    device.lock().unwrap().actions_supported = false;
    let unsupported = service.standalone_action_read(KEY, None).unwrap();
    assert_eq!(unsupported["status"], "unsupported");
    assert_eq!(unsupported["actions"], json!([]));
    assert_eq!(unsupported["states"], json!([]));
    assert!(unsupported["ownership"].is_null());
    assert!(unsupported["catalogueRevision"].is_null());
    device.lock().unwrap().actions_supported = true;
    device.lock().unwrap().drop_command = Some("action describe ".into());
    assert!(service.standalone_action_read(KEY, None).is_err());
    let (unconnected, _) = setup();
    assert!(unconnected.standalone_action_read(KEY, None).unwrap_err().contains("changed"));
}

#[test]
fn standalone_sanitizes_extra_firmware_descriptor_and_state_metadata() {
    let (service, device) = setup();
    connect(&service);
    let original = service.standalone_action_read(KEY, None).unwrap();
    let mut response = device.lock().unwrap().header();
    let mut action = descriptor();
    action["unvalidated"] = json!({"serial":"private"});
    response["actions"] = json!([action]);
    response["total"] = json!(1);
    response["next"] = Value::Null;
    device.lock().unwrap().response_override = Some(("action describe ".into(), response));
    let current = pinned(&service, &original).unwrap();
    assert_eq!(current["actions"], original["actions"]);
    let mut response = device.lock().unwrap().header();
    response["states"] = json!([{"id":"led.boolean.set_enabled","values":[false],"unvalidated":"private"}]);
    device.lock().unwrap().response_override = Some(("action state ".into(), response));
    assert_eq!(pinned(&service, &original).unwrap()["states"], original["states"]);
}
