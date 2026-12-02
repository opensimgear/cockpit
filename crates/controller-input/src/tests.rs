use super::*;
use crate::registry::*;
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn stopped_capture_rejects_game_visibility_activation() {
    let controllers = ControllerService::new(None, false);
    assert!(!controllers.visibility_active());
    controllers.shutdown();
    for operation in ["capture", "preflight", "handoff_preflight", "handoff_validate", "start"] {
        let error = controllers.game_visibility(operation, &json!({})).unwrap_err();
        assert!(error.contains("capture has stopped"), "{error}");
    }
    let error = controllers.wait_game_visibility_phase("unowned", false, std::time::Duration::ZERO).unwrap_err();
    assert!(error.contains("ownership changed"), "{error}");
    assert!(controllers.game_visibility("unknown", &json!({})).is_err());
}

pub(crate) fn fixture(path: &str, serial: Option<&str>) -> Definition {
    let mut axis = Control::new(1, 0x30, 1, 0, 1);
    axis.bits = 16;
    axis.min = -32768;
    axis.max = 32767;
    let mut hat = Control::new(1, 0x39, 2, 1, 2);
    hat.bits = 4;
    hat.min = 1;
    hat.max = 8;
    hat.has_null = true;
    Definition {
        identity: Identity {
            backend: "test".into(),
            vendor_id: 0x231d,
            product_id: 0x200,
            serial: serial.map(str::to_owned),
            collection: "interface-0/collection-1".into(),
            fingerprint: String::new(),
            path: path.into(),
        },
        name: "Controller".into(),
        controls: vec![Control::new(9, 1, 1, 0, 0), axis, hat],
        diagnostics: vec![],
    }
}
#[test]
fn committed_metadata_retains_input_reports_and_new_discoveries_received_during_save() {
    let mut registry=Registry::default();let id=registry.connect(fixture("first",None)).unwrap();
    let before=registry.clone();let mut staged=before.clone();staged.update(&id,"Saved wheel","wheelbase").unwrap();
    registry.report(&id,1,&BTreeMap::from([(0,1),(1,123)])).unwrap();
    let added=registry.connect(fixture("new-during-save",None)).unwrap();
    let live=registry.inspect(&id,0).unwrap();
    registry.commit_metadata(&before,&staged);
    let committed=registry.inspect(&id,0).unwrap();
    assert_eq!(committed["controls"],live["controls"]);
    assert_eq!(committed["source"]["name"],"Saved wheel");
    assert!(registry.inspect(&added,0).is_ok());assert!(registry.dirty);
}

#[test]
fn metadata_reassignment_cannot_restore_a_device_that_disconnected_during_save() {
    let mut registry=Registry::default();let remembered=registry.connect(fixture("old",None)).unwrap();registry.disconnect(&remembered);
    let observed=registry.connect(fixture("new",None)).unwrap();
    let before=registry.clone();let mut staged=before.clone();staged.reassign(&remembered,&observed).unwrap();
    registry.disconnect(&observed);registry.commit_metadata(&before,&staged);
    assert_eq!(registry.inspect(&remembered,0).unwrap()["source"]["online"],false);
    assert!(registry.inspect(&observed,0).is_err());
    assert!(registry.stream_snapshot(&[remembered]).is_err());
}

#[test]
fn failed_controller_commit_keeps_the_previous_visible_metadata() {
    let dir=crate::test_directory();let path=dir.path().join("controllers.json");
    let service=ControllerService::new(Some(path.clone()),false);
    let id=service.registry.lock().unwrap().connect(fixture("a",None)).unwrap();
    service.request(&json!({"command":"controller_list"})).unwrap();
    let other=ControllerService::new(Some(path),false);
    other.request(&json!({"command":"controller_update","sourceId":id,"name":"Other client","role":"panel"})).unwrap();
    let before=service.registry.lock().unwrap().inspect(&id,0).unwrap();
    assert!(service.request(&json!({"command":"controller_update","sourceId":id,"name":"Rejected edit","role":"wheelbase"})).unwrap_err().contains("conflict"));
    assert_eq!(service.registry.lock().unwrap().inspect(&id,0).unwrap(),before);
}
#[test]
fn inventory_snapshot_keeps_identical_devices_and_offline_descriptors_isolated() {
    let mut registry = Registry::default();
    let first = registry.connect(fixture("first", None)).unwrap();
    let second = registry.connect(fixture("second", None)).unwrap();
    let before = registry.resource_inventory();
    assert_eq!(before.sources.len(), 2);
    assert_ne!(first, second);
    assert!(before.sources.iter().all(|source| source.online && !source.baseline_ready));
    registry.disconnect(&first);
    let after = registry.resource_inventory();
    assert_eq!(after.session, before.session);
    let offline = after.sources.iter().find(|source| source.saved.id == first).unwrap();
    assert!(!offline.online);
    assert!(!offline.baseline_ready);
    assert_eq!(offline.controls.len(), 3);
    assert!(after.sources.iter().find(|source| source.saved.id == second).unwrap().online);
    assert!(before.sources.iter().all(|source| source.online));
    let service = ControllerService::new(None, false);
    assert!(service.resource_inventory().sources.is_empty());
    service.shutdown();
}
#[test]
fn signed_unsigned_axes_and_null_hats() {
    let device = fixture("a", None);
    let axis = &device.controls[1];
    let hat = &device.controls[2];
    assert_eq!(
        axis.decode(0x8000).unwrap(),
        Sample {
            native: -32768,
            normalized: Some(-32768)
        }
    );
    assert_eq!(axis.decode(0x7fff).unwrap().normalized, Some(32767));
    assert_eq!(axis.decode(0xffff).unwrap().native, -1);
    assert_eq!(hat.decode(0).unwrap().normalized, None);
    assert_eq!(hat.decode(1).unwrap().normalized, Some(0));
    assert_eq!(hat.decode(8).unwrap().normalized, Some(7));
    let mut unipolar = axis.clone();
    unipolar.min = 0;
    unipolar.max = 1023;
    unipolar.bits = 10;
    assert_eq!(unipolar.decode(0).unwrap().normalized, Some(0));
    assert_eq!(unipolar.decode(1023).unwrap().normalized, Some(32767));
    let mut four = hat.clone();
    four.min = 0;
    four.max = 3;
    assert_eq!(four.decode(3).unwrap().normalized, Some(6));
    four.has_null = false;
    assert!(four.decode(15).is_err());
    four.max = 5;
    assert!(four.decode(2).is_err());
    unipolar.bits = 0;
    assert!(unipolar.decode(0).is_err());
    unipolar.bits = 33;
    assert!(unipolar.decode(0).is_err());
    unipolar.bits = 32;
    unipolar.max = i64::from(u32::MAX);
    assert_eq!(unipolar.decode(u32::MAX).unwrap().normalized, Some(32767));
    unipolar.min = 10;
    unipolar.max = 0;
    assert!(unipolar.decode(0).is_err());
    let unknown = Control::new(0xff01, 1, 0, 0, 0);
    assert_eq!(unknown.decode(1).unwrap().normalized, None);
    for usage in [0xba, 0xbb, 0xc4, 0xc5, 0xc6, 0xc8] {
        assert_eq!(Control::new(2, usage, 0, 0, 0).kind, Kind::Axis);
    }
}
#[test]
fn report_ids_are_atomic_and_stationary_state_is_retained() {
    let mut r = Registry::default();
    let id = r.connect(fixture("a", None)).unwrap();
    assert_eq!(r.inspect(&id, 0).unwrap()["source"]["baselineReady"], false);
    r.report(&id, 1, &BTreeMap::from([(0, 1), (1, 0xffff)]))
        .unwrap();
    assert_eq!(r.inspect(&id, 0).unwrap()["source"]["baselineReady"], false);
    r.report(&id, 2, &BTreeMap::from([(2, 8)])).unwrap();
    let detail = r.inspect(&id, 0).unwrap();
    assert_eq!(detail["source"]["baselineReady"], true);
    for _ in 0..100 {
        assert_eq!(r.inspect(&id, 0).unwrap(), detail);
    }
    r.report(&id, 1, &BTreeMap::from([(1, 0)])).unwrap();
    let after = r.inspect(&id, 0).unwrap();
    assert_eq!(after["controls"][0]["value"]["normalized"], 0);
    assert_eq!(after["controls"][2]["value"]["normalized"], 7);
    r.fault(&id, "gap");
    assert_eq!(r.inspect(&id, 0).unwrap()["source"]["generation"], "2");
    assert!(r.inspect(&id, 0).unwrap()["controls"][0]["value"].is_null());
    r.disconnect(&id);
    assert!(r.report(&id, 1, &BTreeMap::new()).is_err());
    assert_eq!(r.inspect(&id, 0).unwrap()["source"]["online"], false);
    assert_eq!(r.connect(fixture("a", None)).unwrap(), id);
    assert_eq!(r.inspect(&id, 0).unwrap()["source"]["generation"], "3");
    assert!(r.report("missing", 0, &BTreeMap::new()).is_err());
    r.fault("missing", "gap");
    r.disconnect("missing");
    r.disconnect_all();
    assert!(r.id_for_path("a").is_none());
}
#[test]
fn identical_devices_ports_collections_and_explicit_reassignment() {
    let mut r = Registry::default();
    let first = r.connect(fixture("port-a", None)).unwrap();
    let second = r.connect(fixture("port-b", None)).unwrap();
    assert_ne!(first, second);
    r.update(&first, "My pedals", "pedals").unwrap();
    r.disconnect(&first);
    let moved = r.connect(fixture("port-c", None)).unwrap();
    assert_ne!(first, moved);
    r.reassign(&first, &moved).unwrap();
    assert!(r.inspect(&moved, 0).is_err());
    assert_eq!(r.id_for_path("port-c"), Some(first.clone()));
    assert_eq!(r.inspect(&first, 0).unwrap()["source"]["name"], "My pedals");
    assert!(r.reassign(&first, &second).is_err());
    let mut collection = fixture("port-d", None);
    collection.identity.collection = "collection-2".into();
    let different = r.connect(collection).unwrap();
    r.disconnect(&first);
    assert!(r.reassign(&first, &different).is_err());
    assert!(r.reassign("missing", &second).is_err());
    assert!(r.reassign(&first, "missing").is_err());
    let with_serial = r.connect(fixture("s-a", Some("unique"))).unwrap();
    r.disconnect(&with_serial);
    assert_eq!(
        r.connect(fixture("s-b", Some("unique"))).unwrap(),
        with_serial
    );
    let duplicate = r.connect(fixture("s-c", Some("unique"))).unwrap();
    assert_ne!(duplicate, with_serial);
    r.disconnect(&with_serial);
    r.disconnect(&duplicate);
    let ambiguous = r.connect(fixture("s-d", Some("unique"))).unwrap();
    assert_ne!(ambiguous, duplicate);
    assert_ne!(ambiguous, with_serial);
    r.disconnect(&ambiguous);
    let changed = r.connect(fixture("s-d", Some("different"))).unwrap();
    assert_ne!(changed, ambiguous);
}
#[test]
fn inventory_bounds_and_settings_validation() {
    let mut r = Registry::default();
    let id = r.connect(fixture("a", None)).unwrap();
    assert!(r.forget(&id).is_err());
    assert!(r.forget("missing").is_err());
    assert!(r.update(&id, "", "pedals").is_err());
    assert!(r.update(&id, "x", "invalid").is_err());
    assert!(r.update(&id, "x\ny", "panel").is_err());
    assert!(r.update("missing", "x", "panel").is_err());
    let saved = r.saved();
    let mut restored = Registry::default();
    restored.restore(saved.clone()).unwrap();
    assert_eq!(restored.inspect(&id, 0).unwrap()["source"]["online"], false);
    let mut duplicate = saved.clone();
    duplicate.push(saved[0].clone());
    assert!(restored.restore(duplicate).is_err());
    let mut invalid = saved.clone();
    invalid[0].id = "bad".into();
    assert!(restored.restore(invalid).is_err());
    let mut invalid = saved.clone();
    invalid[0].identity.fingerprint = "bad".into();
    assert!(restored.restore(invalid).is_err());
    assert!(restored
        .restore(vec![saved[0].clone(); MAX_SOURCES + 1])
        .is_err());
    restored.forget(&id).unwrap();
    assert_eq!(restored.list(0)["total"], 0);
    let mut vjoy = fixture("vjoy", None);
    vjoy.identity.vendor_id = 0x1234;
    vjoy.identity.product_id = 0xbead;
    assert!(r.connect(vjoy).is_err());
    let mut bad = fixture("", None);
    assert!(r.connect(bad.clone()).is_err());
    bad.identity.path = "b".into();
    bad.controls.push(bad.controls[0].clone());
    assert!(r.connect(bad).is_err());
    let mut generic = fixture("generic", None);
    generic.name = "".into();
    r.connect(generic).unwrap();
    for n in 2..MAX_SOURCES {
        r.connect(fixture(&format!("path-{n}"), None)).unwrap();
    }
    assert_eq!(r.list(0)["sources"].as_array().unwrap().len(), PAGE_SIZE);
    assert_eq!(r.list(MAX_SOURCES)["sources"], json!([]));
    assert!(r.connect(fixture("overflow", None)).is_err());
    assert!(r.list(0).to_string().len() < 65536);
}
#[test]
fn resource_inventory_persists_discovered_identity_before_restart() {
    let dir = crate::test_directory();
    let path = dir.path().join("controllers.json");
    let service = ControllerService::new(Some(path.clone()), false);
    let hardware = fixture("same-local-hid-interface", None);
    let id = service.registry.lock().unwrap().connect(hardware.clone()).unwrap();

    let inventory = service.authoritative_resource_inventory().unwrap();
    assert_eq!(inventory.sources[0].saved.id, id);

    // Reopen before list, inspect or shutdown can flush the first service.
    let reopened = ControllerService::new(Some(path), false);
    let reconnected = reopened.registry.lock().unwrap().connect(hardware).unwrap();
    assert_eq!(reconnected, id);
    assert_eq!(reopened.authoritative_resource_inventory().unwrap().sources.len(), 1);
}

#[test]
fn settings_persist_and_import_cannot_start_capture() {
    let dir = crate::test_directory();
    let path = dir.path().join("controllers.json");
    let service = ControllerService::new(Some(path.clone()), false);
    let id = service
        .registry
        .lock()
        .unwrap()
        .connect(fixture("a", None))
        .unwrap();
    assert!(service
        .request(&json!({"command":"controller_list"}))
        .is_ok());
    assert!(!path.exists());
    assert!(path.with_file_name("cockpit.sqlite3").exists());
    service
        .request(
            &json!({"command":"controller_update","sourceId":id,"name":"Wheel","role":"wheelbase"}),
        )
        .unwrap();
    let second = ControllerService::new(Some(path.clone()), false);
    assert_eq!(second.status()["sources"][0]["name"], "Wheel");
    assert_eq!(second.status()["sources"][0]["online"], false);
    assert_eq!(second.status()["backendStatus"], "unavailable");
    assert!(second
        .request(&json!({"command":"controller_inspect","sourceId":id,"offset":0}))
        .is_ok());
    second
        .request(&json!({"command":"controller_forget","sourceId":id}))
        .unwrap();
    for request in [
        json!({}),
        json!({"command":"bad"}),
        json!({"command":"controller_list","offset":-1}),
        json!({"command":"controller_list","offset":257}),
    ] {
        assert!(second.request(&request).is_err());
    }
    second.shutdown();
    assert!(second
        .request(&json!({"command":"controller_list"}))
        .is_err());
    service.shutdown();
    let db=osg_persistence::Database::for_namespace(&path).unwrap();
    db.commit(&[osg_persistence::Change{domain:"controllers",key:"identities",expected_revision:db.revision("controllers","identities").unwrap(),payload:Some(b"corrupt")}]).unwrap();
    let invalid = ControllerService::new(Some(path.clone()), false);
    assert!(invalid.status()["diagnostic"]
        .as_str()
        .unwrap()
        .contains("not be overwritten"));
    invalid
        .registry
        .lock()
        .unwrap()
        .connect(fixture("b", None))
        .unwrap();
    assert!(invalid
        .request(&json!({"command":"controller_list"}))
        .is_ok());
    assert_eq!(db.read("controllers","identities").unwrap().unwrap().payload,b"corrupt");
    db.commit(&[osg_persistence::Change{domain:"controllers",key:"identities",expected_revision:db.revision("controllers","identities").unwrap(),payload:Some(&vec![b' ';MAX_SETTINGS as usize+1])}]).unwrap();
    let oversized = ControllerService::new(Some(path), false);
    assert!(!oversized.storage_valid);
}
#[test]
fn service_reassignment_and_write_errors_are_explicit() {
    let dir = crate::test_directory();
    let parent = dir.path().join("file");
    std::fs::write(&parent, b"x").unwrap();
    let s = ControllerService::new(Some(parent.join("controllers.json")), false);
    assert!(s.status()["sources"].as_array().unwrap().is_empty());
    let memory = ControllerService::new(None, false);
    let first = memory
        .registry
        .lock()
        .unwrap()
        .connect(fixture("a", None))
        .unwrap();
    memory.registry.lock().unwrap().disconnect(&first);
    let observed = memory
        .registry
        .lock()
        .unwrap()
        .connect(fixture("b", None))
        .unwrap();
    assert!(memory
        .request(&json!({"command":"controller_reassign","sourceId":first,"observedId":observed}))
        .is_ok());
    assert!(memory
        .request(
            &json!({"command":"controller_update","sourceId":first,"name":"Test","role":"panel"})
        )
        .is_ok());
    let path = dir.path().join("valid").join("controllers.json");
    let s = ControllerService::new(Some(path.clone()), false);
    let id = s
        .registry
        .lock()
        .unwrap()
        .connect(fixture("x", None))
        .unwrap();
    let other=ControllerService::new(Some(path),false);
    other.registry.lock().unwrap().connect(fixture("other",None)).unwrap();
    other.request(&json!({"command":"controller_list"})).unwrap();
    assert!(s
        .request(
            &json!({"command":"controller_update","sourceId":id,"name":"Test","role":"controller"})
        )
        .is_err());
    assert!(s.registry.lock().unwrap().dirty);
}

#[test]
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn native_platforms_stay_gated_for_ordinary_startup() {
    let service = ControllerService::new(None, true);
    assert_eq!(service.status()["backendStatus"], "unavailable");
    assert!(service.status()["diagnostic"]
        .as_str()
        .unwrap()
        .contains("qualification"));
    assert!(service.worker.lock().unwrap().is_none());
    service.shutdown();
}

#[test]
fn diagnostic_only_descriptors_cannot_establish_an_input_baseline() {
    let mut r = Registry::default();
    let mut device = fixture("diagnostic", None);
    for control in &mut device.controls {
        control.kind = Kind::Diagnostic;
    }
    let id = r.connect(device).unwrap();
    r.report(&id, 1, &BTreeMap::from([(0, 0), (1, 1)])).unwrap();
    assert_eq!(r.inspect(&id, 0).unwrap()["source"]["baselineReady"], false);
}

#[test]
fn visibility_sources_require_current_physical_windows_baselines() {
    let mut registry = Registry::default();
    let mut definition = fixture("physical", None);
    definition.identity.backend = "windows-raw-input".into();
    let id = registry.connect(definition).unwrap();
    assert!(registry
        .visibility_sources(std::slice::from_ref(&id))
        .is_err());
    registry
        .report(&id, 1, &BTreeMap::from([(0, 0), (1, 0)]))
        .unwrap();
    registry.report(&id, 2, &BTreeMap::from([(2, 0)])).unwrap();
    assert_eq!(
        registry
            .visibility_sources(std::slice::from_ref(&id))
            .unwrap()[0]
            .interface,
        "physical"
    );
    registry.disconnect(&id);
    assert!(registry.visibility_sources(&[id]).is_err());
    for virtual_target in [false, true] {
        let mut definition = fixture(if virtual_target { "vjoy" } else { "synthetic" }, None);
        if virtual_target {
            definition.identity.backend = "windows-raw-input".into();
            definition.identity.vendor_id = 0x1234;
            definition.identity.product_id = 0xbead;
        }
        if virtual_target {
            assert!(registry.connect(definition).is_err());
            continue;
        }
        let id = registry.connect(definition).unwrap();
        registry
            .report(&id, 1, &BTreeMap::from([(0, 0), (1, 0)]))
            .unwrap();
        registry.report(&id, 2, &BTreeMap::from([(2, 0)])).unwrap();
        assert!(registry.visibility_sources(&[id]).is_err());
    }
}
