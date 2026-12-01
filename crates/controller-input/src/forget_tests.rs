use super::*;
use crate::tests::fixture;
use serde_json::json;

#[test]
fn forget_preview_fences_reconnect_and_preserves_a_stale_target() {
    let service = ControllerService::new(None, false);
    let id = service.registry.lock().unwrap().connect(fixture("old", None)).unwrap();
    let preview_request = json!({"command":"controller_forget_preview","sourceId":id});
    assert!(service.request(&preview_request).is_err());
    service.registry.lock().unwrap().disconnect(&id);
    let preview = service.request(&preview_request).unwrap();
    assert_eq!(preview["source"]["online"], false);
    assert!(!preview.to_string().contains("identity"));
    service.registry.lock().unwrap().connect(fixture("old", None)).unwrap();
    service.registry.lock().unwrap().disconnect(&id);
    let stale = json!({"command":"controller_forget","sourceId":id,
        "expectedInventoryHash":preview["expectedInventoryHash"]});
    assert!(service.request(&stale).unwrap_err().starts_with("Controller forget evidence changed"));
    assert!(service.registry.lock().unwrap().inspect(&id, 0).is_ok());
    let fresh = service.request(&preview_request).unwrap();
    assert_ne!(fresh["expectedInventoryHash"], preview["expectedInventoryHash"]);
    let mut request = stale;
    request["expectedInventoryHash"] = fresh["expectedInventoryHash"].clone();
    service.request(&request).unwrap();
    assert!(service.registry.lock().unwrap().inspect(&id, 0).is_err());
}

#[test]
fn forget_evidence_tracks_metadata_and_removal_survives_storage_reopen() {
    let directory = crate::test_directory();
    let path = directory.path().join("controllers.json");
    let service = ControllerService::new(Some(path.clone()), false);
    let id = service.registry.lock().unwrap().connect(fixture("old", None)).unwrap();
    service.registry.lock().unwrap().disconnect(&id);
    let preview_request = json!({"command":"controller_forget_preview","sourceId":id});
    let original = service.request(&preview_request).unwrap();
    service.registry.lock().unwrap().connect(fixture("unrelated", None)).unwrap();
    assert_eq!(service.request(&preview_request).unwrap(), original);
    service.request(&json!({"command":"controller_update","sourceId":id,"name":"Remembered wheel","role":"wheelbase"})).unwrap();
    let renamed = service.request(&preview_request).unwrap();
    assert_ne!(renamed["expectedInventoryHash"], original["expectedInventoryHash"]);
    for expected in [Value::Null, json!("sha256:stale"), json!(42)] {
        assert!(service.request(&json!({"command":"controller_forget","sourceId":id,
            "expectedInventoryHash":expected})).unwrap_err().starts_with("Controller forget evidence changed"));
    }
    service.request(&json!({"command":"controller_forget","sourceId":id,
        "expectedInventoryHash":renamed["expectedInventoryHash"]})).unwrap();
    let reopened = ControllerService::new(Some(path), false);
    assert!(reopened.request(&json!({"command":"controller_inspect","sourceId":id})).is_err());
}

#[test]
fn forget_receipt_rejects_reconnection_during_persistence() {
    for disconnect_again in [false, true] {
        let mut registry = Registry::default();
        let id = registry.connect(fixture("old", None)).unwrap();
        registry.disconnect(&id);
        let before = registry.clone();
        let mut staged = before.clone();
        staged.forget(&id).unwrap();
        registry.connect(fixture("old", None)).unwrap();
        if disconnect_again {
            registry.disconnect(&id);
        }
        registry.commit_metadata(&before, &staged);
        assert!(registry.forget_receipt(&id).unwrap_err().starts_with(CONTROLLER_FORGET_OUTCOME_UNCERTAIN));
        assert_eq!(registry.inspect(&id, 0).unwrap()["source"]["online"], !disconnect_again);
        assert!(registry.dirty);
    }
}
