use super::*;
use sha2::{Digest, Sha256};

fn snapshot(at: u64) -> Value {
    json!({"observedAt":at,"virtualDevices":[{"id":"vjoy:1","name":"vJoy Device 1","backend":"vjoy","slot":1,
        "status":"free","available":true,"owner":null,"ownerPid":null,"createdByCockpit":true,"diagnostics":[],"buttons":8}],
        "diagnostics":["Physical source diagnostic"],"visibilityInspected":true,"hiddenDevices":[],"controllerAssociations":[]})
}
fn page(runtime: &Runtime, id: &str, offset: u64) -> Result<Value, String> {
    runtime.read_model_page(&json!({"command":"system_inventory_read_model_page","id":id,"offset":offset}))
}
fn decode(runtime: &Runtime, node: &Value) -> Value {
    if let Some(reference) = node.get("$gamePage") {
        let id = reference["id"].as_str().unwrap();
        let mut bytes = String::new(); let mut offset = 0;
        loop {
            let reply = page(runtime, id, offset).unwrap();
            assert_eq!(reply["offset"], offset);
            assert_eq!(reply["total"], reference["bytes"]);
            let chunk = reply["chunk"].as_str().unwrap();
            assert!(chunk.len() <= 8192); bytes.push_str(chunk);
            let Some(next) = reply["nextOffset"].as_u64() else { break; };
            assert_eq!(next as usize, bytes.len()); offset = next;
        }
        assert_eq!(bytes.len() as u64, reference["bytes"].as_u64().unwrap());
        assert_eq!(id, format!("sha256:{:x}", Sha256::digest(bytes.as_bytes())));
        if reference["kind"] == "text" { return Value::String(bytes); }
        let body: Value = serde_json::from_str(&bytes).unwrap();
        if body["type"] == "branch" {
            let children = body["chunks"].as_array().unwrap().iter().map(|child| decode(runtime, child));
            if reference["kind"] == "array" { return json!(children.flat_map(|child| child.as_array().unwrap().clone()).collect::<Vec<_>>()); }
            return Value::Object(children.flat_map(|child| child.as_object().unwrap().clone()).collect());
        }
        if reference["kind"] == "array" { return decode(runtime, &body["items"]); }
        return Value::Object(body["entries"].as_array().unwrap().iter().map(|entry|
            (entry[0].as_str().unwrap().to_string(), decode(runtime, &entry[1]))).collect());
    }
    match node {
        Value::Array(rows) => Value::Array(rows.iter().map(|row| decode(runtime, row)).collect()),
        Value::Object(fields) => Value::Object(fields.iter().map(|(key,value)| (key.clone(),decode(runtime,value))).collect()),
        _ => node.clone(),
    }
}

#[test]
fn pending_and_unsupported_baselines_are_source_owned_and_always_opaque() {
    for native in [true, false] {
        let runtime = Runtime::new(native);
        let observations = crate::observations::Runtime::new(); runtime.observe(&observations).unwrap();
        let frame = observations.broker().subscribe("devices-ui", "ui", TOPIC).unwrap().try_recv().unwrap().unwrap();
        let manifest = &frame.payload.unwrap()["devices"];
        assert_eq!(manifest["ready"], !native);
        assert!(manifest["error"].is_null());
        if native { assert!(manifest["virtual"].is_null() && manifest["topology"].is_null()); }
        else {
            assert_eq!(manifest["virtual"]["$gamePage"]["kind"], "object");
            assert_eq!(decode(&runtime, &manifest["virtual"]), json!({"virtualDevices":[],"diagnostics":[]}));
            assert_eq!(decode(&runtime, &manifest["topology"]), json!({"hiddenDevices":[],"controllerAssociations":[]}));
        }
        assert!(runtime.worker.lock().unwrap().is_none());
    }
}

#[test]
fn complete_private_topology_uses_bounded_pages_and_reuses_unchanged_physical_roots() {
    let runtime = Runtime::new(true);
    let observations = crate::observations::Runtime::new(); runtime.observe(&observations).unwrap();
    let mut reader = observations.broker().subscribe("devices-ui", "ui", TOPIC).unwrap(); reader.try_recv().unwrap();
    let mut value = snapshot(1);
    value["hiddenDevices"] = json!((0..100).map(|id| json!({"id":format!("private-{id}"),
        "instanceId":format!("USB\\private-{id}"),"interfacePaths":["秘密".repeat(5000)],"diagnostics":[]})).collect::<Vec<_>>());
    value["controllerAssociations"] = json!((0..100).map(|id| json!({"controllerId":format!("controller-{id}"),
        "usbKey":format!("private-alias-{id}"),"evidence":["physical-match"]})).collect::<Vec<_>>());
    runtime.commit(value.clone());
    let wire = reader.try_recv().unwrap().unwrap().payload.unwrap();
    assert!(!wire.to_string().contains("private-") && !wire.to_string().contains("秘密"));
    let first = &wire["devices"];
    let exact = decode(&runtime, &first["topology"]);
    assert_eq!(exact["hiddenDevices"], value["hiddenDevices"]);
    assert_eq!(exact["controllerAssociations"], value["controllerAssociations"]);
    assert_eq!(decode(&runtime, &first["virtual"])["virtualDevices"], value["virtualDevices"]);
    assert_eq!(decode(&runtime, &first["virtual"])["diagnostics"], value["diagnostics"]);
    let topology_buffer = runtime.read_model.prepared.lock().unwrap().topology_source.as_ref().unwrap()["hiddenDevices"].as_array().unwrap().as_ptr();
    value["virtualDevices"][0]["status"] = json!("busy"); value["virtualDevices"][0]["ownerPid"] = json!(45);
    runtime.commit(value.clone());
    let latest = reader.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(latest["devices"]["topology"], first["topology"]);
    assert_ne!(latest["devices"]["virtual"], first["virtual"]);
    assert_eq!(runtime.read_model.prepared.lock().unwrap().topology_source.as_ref().unwrap()["hiddenDevices"].as_array().unwrap().as_ptr(), topology_buffer);
    assert_eq!(decode(&runtime, &latest["devices"]["virtual"])["virtualDevices"], value["virtualDevices"]);
    assert_eq!(decode(&runtime, &first["topology"]), exact, "Current physical pages cannot expire on a vJoy-only update");
}

#[test]
fn source_errors_are_explicit_and_unrelated_compact_fields_remain_available() {
    let runtime = Runtime::new(true);
    let observations = crate::observations::Runtime::new(); runtime.observe(&observations).unwrap();
    let mut reader = observations.broker().subscribe("devices-ui", "ui", TOPIC).unwrap(); reader.try_recv().unwrap();
    let mut value = snapshot(1); value["controllerAssociations"] = Value::Null;
    runtime.commit(value);
    let wire = reader.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(wire["ready"], true); assert_eq!(wire["virtualDevices"][0]["id"], "vjoy:1");
    assert_eq!(wire["devices"]["ready"], false); assert!(wire["devices"]["error"].as_str().unwrap().contains("incomplete"));
    assert!(wire["devices"]["virtual"].is_null() && wire["devices"]["topology"].is_null());
    runtime.commit(snapshot(2));
    assert_eq!(reader.try_recv().unwrap().unwrap().payload.unwrap()["devices"]["ready"], true);
    let mut oversized = snapshot(3); oversized["hiddenDevices"] = json!(vec![json!({});4097]);
    assert!(runtime.read_model.prepare(Some(&oversized))["error"].as_str().unwrap().contains("row bound"));
}

#[test]
fn explicit_projection_retry_can_reissue_expired_pages_without_a_provider_read() {
    let runtime = Runtime::new(true);
    let observations = crate::observations::Runtime::new(); runtime.observe(&observations).unwrap();
    let mut reader = observations.broker().subscribe("devices-ui", "ui", TOPIC).unwrap(); reader.try_recv().unwrap();
    runtime.commit(snapshot(1)); reader.try_recv().unwrap();
    runtime.read_model.pages.clear();
    assert_eq!(runtime.inventory_payload(Some(&snapshot(1)))["devices"]["ready"],false);
    runtime.retry_inventory_projection();
    let recovered = reader.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(recovered["devices"]["ready"],true);
    assert_eq!(decode(&runtime,&recovered["devices"]["virtual"])["virtualDevices"],snapshot(1)["virtualDevices"]);
    runtime.retry_inventory_projection();
    assert!(reader.try_recv().unwrap().is_none());
}

#[test]
fn immutable_cache_bounds_pin_current_roots_and_expire_only_old_unpinned_pages() {
    let owner = Owner::with_limits(PageLimits { bytes: 1200, blobs: 5, blob_bytes: 800, scopes: 1 });
    let mut value = snapshot(1); value["virtualDevices"] = json!([]); value["diagnostics"] = json!([]);
    let first = owner.prepare(Some(&value)); let old = first["topology"]["$gamePage"]["id"].as_str().unwrap();
    let mut latest = first.clone();
    for index in 0..20 { value["hiddenDevices"] = json!([{"id":index,"label":"x".repeat(150)}]); latest = owner.prepare(Some(&value)); assert_eq!(latest["ready"],true); }
    assert!(owner.pages.get(old,0).is_err());
    assert!(owner.pages.get(latest["topology"]["$gamePage"]["id"].as_str().unwrap(),0).is_ok());
    let tiny = Owner::with_limits(PageLimits { bytes: 1, blobs: 1, blob_bytes: 1, scopes: 1 });
    let error = tiny.prepare(Some(&snapshot(1))); assert_eq!(error["ready"],false); assert!(error["error"].is_string());
    let bounded = Owner::with_limits(PageLimits { bytes: 4096, blobs: 20, blob_bytes: 32, scopes: 1 });
    assert_eq!(bounded.prepare(Some(&snapshot(1)))["ready"],false);
}

#[test]
fn cache_only_page_requests_reject_unissued_paths_offsets_fields_and_closed_sources() {
    let runtime = Runtime::new(false);
    let observations = crate::observations::Runtime::new(); runtime.observe(&observations).unwrap();
    let wire = runtime.inventory_payload(runtime.snapshot.lock().unwrap().as_ref().map(|snapshot| &snapshot.value));
    let id = wire["devices"]["topology"]["$gamePage"]["id"].as_str().unwrap();
    assert!(page(&runtime,id,0).is_ok());
    for bad in ["C:/private", "../../file", "sha256:bad", &format!("sha256:{}","a".repeat(64))] { assert!(page(&runtime,bad,0).is_err()); }
    assert!(page(&runtime,id,MAX_BLOB_BYTES as u64 + 1).is_err());
    assert!(runtime.read_model_page(&json!({"command":"system_inventory_read_model_page","id":id,"offset":0,"refresh":true})).is_err());
    runtime.shutdown(); assert!(page(&runtime,id,0).is_err());
}

#[test]
fn gateway_pages_are_local_ui_only_without_profile_admission_or_mcp_metadata_leaks() {
    let manager = crate::gateways::GatewayManager::mcp_test_manager();
    let broker = manager.observation_runtime().broker();
    let frame = broker.subscribe("devices-ui", "ui", TOPIC).unwrap().try_recv().unwrap().unwrap();
    let id = frame.payload.unwrap()["devices"]["topology"]["$gamePage"]["id"].as_str().unwrap().to_string();
    let request = json!({"command":"system_inventory_read_model_page","clientId":"native-devices-page-client","id":id,"offset":0});
    let reply = manager.request(request.clone());
    assert_eq!(reply["ok"],true); assert!(reply["state"]["systemInventoryReadModelPage"]["chunk"].is_string());
    assert_eq!(manager.mcp_request(request.clone())["ok"],false);
    let mut invalid = request; invalid["path"] = json!("forbidden");
    assert_eq!(manager.request(invalid)["ok"],false);
    assert_eq!(manager.mcp_request(json!({"command":"system_inventory","clientId":"mcp-devices-read-client"}))["ok"],true,
        "Existing explicit MCP inspection must retain capability parity");
    let mcp = broker.subscribe("mcp-reader", "mcp", TOPIC).unwrap().try_recv().unwrap().unwrap();
    assert!(!mcp.payload.unwrap()["devices"].to_string().contains("hiddenDevices"));
    manager.shutdown();
}
