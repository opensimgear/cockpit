use super::*;
use crate::tests::fixture;
use serde_json::json;
use std::collections::BTreeMap;

#[test]
fn reassignment_preview_rejects_reconnected_evidence_before_metadata_changes() {
    let service = ControllerService::new(None, false);
    let remembered = service.registry.lock().unwrap().connect(fixture("old", None)).unwrap();
    service.registry.lock().unwrap().disconnect(&remembered);
    let observed = service.registry.lock().unwrap().connect(fixture("new", None)).unwrap();
    let preview_request = json!({"command":"controller_reassign_preview","sourceId":remembered,"observedId":observed});
    let preview = service.request(&preview_request).unwrap();
    assert_eq!(preview["source"]["online"], false);
    assert_eq!(preview["observed"]["online"], true);
    let serialized = preview.to_string();
    assert!(!serialized.contains("fingerprint") && !serialized.contains("identity"));
    service.registry.lock().unwrap().disconnect(&observed);
    assert_eq!(service.registry.lock().unwrap().connect(fixture("new", None)).unwrap(), observed);
    let stale = json!({"command":"controller_reassign","sourceId":remembered,"observedId":observed,
        "expectedInventoryHash":preview["expectedInventoryHash"]});
    assert!(service.request(&stale).unwrap_err().starts_with("Controller reassignment evidence changed"));
    assert!(service.registry.lock().unwrap().inspect(&observed, 0).is_ok());
    assert_eq!(service.registry.lock().unwrap().inspect(&remembered, 0).unwrap()["source"]["online"], false);
    let refreshed = service.request(&preview_request).unwrap();
    assert_ne!(refreshed["expectedInventoryHash"], preview["expectedInventoryHash"]);
    let mut fresh = stale;
    fresh["expectedInventoryHash"] = refreshed["expectedInventoryHash"].clone();
    let applied = service.request(&fresh);
    assert!(applied.is_ok());
    assert!(service.registry.lock().unwrap().inspect(&observed, 0).is_err());
    assert_eq!(service.registry.lock().unwrap().inspect(&remembered, 0).unwrap()["source"]["online"], true);
}

#[test]
fn reassignment_hash_ignores_reports_and_unrelated_sources_but_covers_saved_metadata() {
    let service = ControllerService::new(None, false);
    let remembered = service.registry.lock().unwrap().connect(fixture("old", None)).unwrap();
    service.registry.lock().unwrap().disconnect(&remembered);
    let observed = service.registry.lock().unwrap().connect(fixture("new", None)).unwrap();
    let request = json!({"command":"controller_reassign_preview","sourceId":remembered,"observedId":observed});
    let initial = service.request(&request).unwrap();
    service.registry.lock().unwrap().report(&observed, 1, &BTreeMap::from([(0, 1), (1, 123)])).unwrap();
    service.registry.lock().unwrap().connect(fixture("unrelated", None)).unwrap();
    assert_eq!(service.request(&request).unwrap(), initial);
    service.request(&json!({"command":"controller_update","sourceId":remembered,"name":"Remembered wheel","role":"wheelbase"})).unwrap();
    let renamed = service.request(&request).unwrap();
    assert_ne!(renamed["expectedInventoryHash"], initial["expectedInventoryHash"]);
    assert_eq!(renamed["source"]["name"], "Remembered wheel");
    for expected in [Value::Null, json!("sha256:stale"), json!(42)] {
        assert!(service.request(&json!({"command":"controller_reassign","sourceId":remembered,"observedId":observed,
            "expectedInventoryHash":expected})).unwrap_err().starts_with("Controller reassignment evidence changed"));
    }
    service.registry.lock().unwrap().disconnect(&observed);
    assert!(service.request(&json!({"command":"controller_reassign","sourceId":remembered,"observedId":observed,
        "expectedInventoryHash":renamed["expectedInventoryHash"]})).unwrap_err().starts_with("Controller reassignment evidence changed"));
    assert!(service.request(&request).is_err());
    assert!(service.request(&json!({"command":"controller_reassign_preview","sourceId":remembered,"observedId":remembered})).is_err());
}
