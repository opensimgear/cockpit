use super::*;

fn snapshot(at: u64) -> Value {
    json!({"observedAt":at,"virtualDevices":[{
        "backend":"vjoy","slot":3,"id":"vjoy:3","name":"Private label","status":"free","configured":true,
        "buttons":12,"axes":[{"usage":48,"min":0,"max":32767,"private":"descriptor bytes"}],
        "continuousHats":1,"discreteHats":0,"forceFeedback":false,
        "ownerPid":42,"owner":"Private process","layout":{"private":"saved settings"},
    }],"drivers":{"supported":true},"diagnostics":["Private driver path"],
        "hiddenDevices":[{"interfacePath":"private"}],"controllerAssociations":[{"private":"catalogue"}]})
}

#[test]
fn pending_unsupported_and_late_baselines_are_retained_without_acquisition() {
    for native in [true, false] {
        let runtime = Runtime::new(native);
        let observations = crate::observations::Runtime::new();
        runtime.observe(&observations).unwrap();
        let broker = observations.broker();
        for audience in ["ui", "browser"] {
            let mut reader = broker.subscribe("slot-picker", audience, VJOY_DEMAND).unwrap();
            let frame = reader.try_recv().unwrap().unwrap();
            let body = frame.payload.unwrap();
            assert_eq!(frame.source, "system-inventory");
            assert_eq!(body["ready"], !native);
            assert_eq!(body["virtualDevices"], json!([]));
            if native { assert!(body["observedAt"].is_null()); }
            else { assert!(body["observedAt"].as_u64().unwrap() > 0); }
        }
        assert!(broker.subscribe("passive-mcp", "mcp", VJOY_DEMAND).is_err(),
            "MCP capability reads must not turn a passive reader into SDK sampling demand");
        assert!(broker.subscribe("panel-client", "panel", VJOY_DEMAND).is_err());
        assert!(runtime.worker.lock().unwrap().is_none());
        if native { assert!(runtime.snapshot.lock().unwrap().is_none()); }
    }
    let runtime = Runtime::new(true);
    runtime.commit(snapshot(5));
    let observations = crate::observations::Runtime::new();
    runtime.observe(&observations).unwrap();
    let frame = observations.broker().subscribe("late-picker", "ui", VJOY_DEMAND).unwrap()
        .try_recv().unwrap().unwrap();
    assert_eq!(frame.payload.unwrap(), payload(Some(&snapshot(5))));
}

#[test]
fn capability_rows_exclude_private_data_and_preserve_supported_layout_evidence() {
    assert_eq!(payload(None), json!({"ready":false,"observedAt":null,"virtualDevices":[]}));
    let projected = payload(Some(&snapshot(1)));
    assert_eq!(projected, json!({"ready":true,"observedAt":1,"virtualDevices":[{
        "backend":"vjoy","slot":3,"status":"free","configured":true,"buttons":12,
        "axes":[{"usage":48,"min":0,"max":32767}],
        "continuousHats":1,"discreteHats":0,"forceFeedback":false,
    }]}));
    assert!(!projected.to_string().contains("private"));
    assert!(!projected.to_string().contains("owner"));
}

#[test]
fn malformed_rows_and_unknown_capabilities_never_fabricate_a_usable_layout() {
    for value in [json!({}), json!({"observedAt":0,"virtualDevices":[]}),
        json!({"observedAt":1,"virtualDevices":null})] {
        assert_eq!(payload(Some(&value)), payload(None));
    }
    let mut value = snapshot(1);
    value["virtualDevices"] = json!([
        {"backend":"other","slot":1}, {"backend":"vjoy","slot":0},
        {"backend":"vjoy","slot":17}, {"backend":"vjoy","slot":2,"status":2,
            "configured":"yes","buttons":129,"axes":[{"usage":48,"min":0,"max":2147483648_i64}],
            "continuousHats":5,"discreteHats":-1,"forceFeedback":1},
        {"backend":"vjoy","slot":2,"buttons":10},
        {"backend":"vjoy","slot":1},
    ]);
    let rows = payload(Some(&value))["virtualDevices"].as_array().unwrap().clone();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["slot"], 1);
    assert_eq!(rows[1]["slot"], 2);
    for row in rows {
        assert_eq!(row["status"], "unknown");
        for key in ["configured","buttons","axes","continuousHats","discreteHats","forceFeedback"] {
            assert!(row[key].is_null(), "Invalid or absent {key} must remain unknown");
        }
    }
    for axes in [Value::Null, json!([{"usage":65536,"min":0,"max":32767}]),
        json!([{"usage":48,"min":-2147483649_i64,"max":32767}]), json!(vec![json!({}); 17])] {
        value["virtualDevices"] = snapshot(1)["virtualDevices"].clone();
        value["virtualDevices"][0]["axes"] = axes;
        assert!(payload(Some(&value))["virtualDevices"][0]["axes"].is_null());
    }
    value = snapshot(1);
    // Valid but unsupported layouts must reach the existing layout validator.
    value["virtualDevices"][0]["forceFeedback"] = json!(true);
    value["virtualDevices"][0]["discreteHats"] = json!(1);
    value["virtualDevices"][0]["axes"] = json!([{"usage":999,"min":-10,"max":10}]);
    let projected = payload(Some(&value));
    assert_eq!(projected["virtualDevices"][0]["forceFeedback"], true);
    assert_eq!(projected["virtualDevices"][0]["discreteHats"], 1);
    assert_eq!(projected["virtualDevices"][0]["axes"], value["virtualDevices"][0]["axes"]);
}

#[test]
fn unrelated_commits_keep_capability_readers_quiet_and_changes_replay_monotonically() {
    let runtime = Runtime::new(true);
    let observations = crate::observations::Runtime::new();
    runtime.observe(&observations).unwrap();
    let mut reader = observations.broker().subscribe("visible-picker", "ui", VJOY_DEMAND).unwrap();
    reader.try_recv().unwrap().unwrap();
    runtime.commit(snapshot(5));
    let first = reader.try_recv().unwrap().unwrap();
    assert_eq!(first.payload.unwrap()["observedAt"], 5);
    let mut value = snapshot(1);
    value["drivers"] = json!({"supported":false});
    value["hiddenDevices"] = json!([]);
    value["virtualDevices"][0]["ownerPid"] = json!(99);
    runtime.commit(value.clone());
    assert!(reader.try_recv().unwrap().is_none());
    value["virtualDevices"][0]["status"] = json!("busy");
    runtime.commit(value.clone());
    let busy = reader.try_recv().unwrap().unwrap();
    assert_eq!(busy.payload.as_ref().unwrap()["observedAt"], 7);
    assert_eq!(busy.payload.as_ref().unwrap()["virtualDevices"][0]["status"], "busy");
    value["virtualDevices"][0]["buttons"] = json!(16);
    runtime.commit(value);
    let changed = reader.try_recv().unwrap().unwrap();
    assert!(changed.revision > busy.revision);
    assert_eq!(changed.payload.as_ref().unwrap()["virtualDevices"][0]["buttons"], 16);
    let latest = observations.broker().subscribe("reopened-picker", "browser", VJOY_DEMAND).unwrap()
        .try_recv().unwrap().unwrap();
    assert_eq!(latest.payload, changed.payload);
    assert_eq!(latest.revision, changed.revision);
}

#[test]
fn malformed_projection_budget_failure_withdraws_stale_capabilities() {
    let runtime = Runtime::new(true);
    let observations = crate::observations::Runtime::new();
    runtime.observe(&observations).unwrap();
    let mut value = snapshot(1);
    value["virtualDevices"][0]["status"] = json!("x".repeat(1_100_000));
    runtime.commit(value);
    assert!(!observations.broker().available_to(VJOY_DEMAND, "ui"));
}
