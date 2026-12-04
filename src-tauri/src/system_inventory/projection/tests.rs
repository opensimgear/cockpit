use super::*;

fn snapshot(at: u64) -> Value {
    json!({"observedAt":at,"drivers":{"supported":true,"vjoy":{"installed":true}},
        "virtualDevices":[{"id":"vjoy:1","name":"vJoy Device 1","status":"busy","owner":"Process 42",
            "ownerPid":42,"buttons":32,"layout":{"private":"not-rendered"}}],
        "diagnostics":["Physical device at private path", "Virtual device inventory is unavailable: failed SDK", "VJOY source unavailable"],
        "hiddenDevices":[{"interfacePath":"private".repeat(200_000)}],
        "controllerAssociations":[{"private":"catalogue evidence"}]})
}

#[test]
fn native_pending_and_retained_rows_expose_only_rendered_inventory() {
    let runtime = Runtime::new(true);
    let observations = crate::observations::Runtime::new();
    runtime.observe(&observations).unwrap();
    assert!(runtime.snapshot.lock().unwrap().is_none(), "Subscription setup must not inspect SDK providers");
    let mut ui = observations.broker().subscribe("settings-ui", "ui", TOPIC).unwrap();
    let mut pending = ui.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(pending.as_object_mut().unwrap().remove("devices"), Some(json!({
        "ready":false,"error":null,"observedAt":null,"visibilityInspected":false,"virtual":null,"topology":null,
    })));
    assert_eq!(pending, json!({
        "ready":false,"observedAt":null,"virtualDevices":[],"diagnostics":[],
    }));
    runtime.commit(snapshot(5));
    let frame = ui.try_recv().unwrap().unwrap();
    assert_eq!(frame.source, "system-inventory");
    let mut compact = frame.payload.clone().unwrap();
    assert_eq!(compact.as_object_mut().unwrap().remove("devices").unwrap()["ready"], true);
    assert_eq!(compact, json!({"ready":true,"observedAt":5,
        "virtualDevices":[{"id":"vjoy:1","name":"vJoy Device 1","status":"busy","owner":"Process 42"}],
        "diagnostics":["Virtual device inventory is unavailable: failed SDK", "VJOY source unavailable"],
    }));
    assert!(serde_json::to_vec(&frame.payload).unwrap().len() < 1500);
    for audience in ["ui", "browser", "mcp"] {
        let mut reader = observations.broker().subscribe("reopened-settings", audience, TOPIC).unwrap();
        let baseline = reader.try_recv().unwrap().unwrap();
        assert_eq!(baseline.payload, frame.payload);
        assert_eq!(baseline.revision, frame.revision);
    }
    assert!(observations.broker().subscribe("panel-client", "panel", TOPIC).is_err());
}

#[test]
fn non_native_registration_retains_unsupported_baselines_without_a_capture() {
    let runtime = Runtime::new(false);
    let observations = crate::observations::Runtime::new();
    runtime.observe(&observations).unwrap();
    let broker = observations.broker();
    let mut inventory = broker.subscribe("browser-client", "browser", TOPIC).unwrap();
    let baseline = inventory.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(baseline["ready"], true);
    assert!(baseline["observedAt"].as_u64().unwrap() > 0);
    assert_eq!(baseline["virtualDevices"], json!([]));
    assert_eq!(baseline["diagnostics"], json!([]));
    let mut drivers = broker.subscribe("browser-client", "browser", DRIVERS_TOPIC).unwrap();
    assert_eq!(drivers.try_recv().unwrap().unwrap().payload, Some(installed::unsupported()));
    runtime.changed();
    assert_eq!(inventory.try_recv().unwrap().unwrap().payload, Some(baseline));
}

#[test]
fn commits_and_late_registration_preserve_monotonic_source_state_and_driver_scope() {
    let runtime = Runtime::new(true);
    runtime.commit(snapshot(7));
    let observations = crate::observations::Runtime::new();
    runtime.observe(&observations).unwrap();
    let broker = observations.broker();
    let mut inventory = broker.subscribe("settings-ui", "ui", TOPIC).unwrap();
    assert_eq!(inventory.try_recv().unwrap().unwrap().payload.unwrap()["observedAt"], 7);
    let mut drivers = broker.subscribe("driver-ui", "ui", DRIVERS_TOPIC).unwrap();
    drivers.try_recv().unwrap().unwrap();
    let mut value = snapshot(1);
    value["drivers"]["vjoy"]["installed"] = json!(false);
    runtime.commit(value.clone());
    assert!(inventory.try_recv().unwrap().is_none(), "Driver-only commits must not invalidate inventory consumers");
    assert_eq!(drivers.try_recv().unwrap().unwrap().payload.unwrap()["vjoy"]["installed"], false);
    value["virtualDevices"][0]["owner"] = Value::Null;
    runtime.commit(value);
    let frame = inventory.try_recv().unwrap().unwrap();
    let payload = frame.payload.unwrap();
    assert_eq!(payload["observedAt"], 9);
    assert!(payload["virtualDevices"][0]["owner"].is_null());
    assert!(drivers.try_recv().unwrap().is_none());
    let mut reopened = broker.subscribe("reopened-ui", "ui", TOPIC).unwrap();
    let latest = reopened.try_recv().unwrap().unwrap();
    assert_eq!(latest.revision, frame.revision);
    assert_eq!(latest.payload, Some(payload));
}

#[test]
fn projection_encoding_failure_withdraws_the_old_baseline() {
    let runtime = Runtime::new(true);
    let observations = crate::observations::Runtime::new();
    runtime.observe(&observations).unwrap();
    let mut reader = observations.broker().subscribe("settings-ui", "ui", TOPIC).unwrap();
    reader.try_recv().unwrap().unwrap();
    let mut value = snapshot(1);
    value["diagnostics"] = json!([format!("Virtual inventory {}", "x".repeat(1_100_000))]);
    runtime.commit(value);
    assert!(!observations.broker().available_to(TOPIC, "ui"));
    assert!(observations.broker().subscribe("reopened-ui", "ui", TOPIC).is_err());
}
