use crate::{persistence::test_support, *};
use serde_json::json;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

fn begin_pending(hub: &Hub, companion: &str, kind: &str) -> (String, String) {
    let offer = hub
        .command(&json!({"command":"companion_pair_offer","kind":kind}))
        .unwrap();
    let secret = offer["secret"].as_str().unwrap().to_owned();
    let request = hub.handle_wire(json!({"type":"pair","secret":secret,"companionId":companion,"name":"Test Device","version":1}), "pairing", hub.now_ms());
    (request["requestId"].as_str().unwrap().to_owned(), secret)
}

#[test]
fn preview_is_passive_exact_and_contains_no_pairing_secret_or_token() {
    let hub = Hub::new("approval-host".into(), Arc::new(NullSourceSink));
    let (request_id, secret) = begin_pending(&hub, "approval-device", "esp32");
    let before = hub.command(&json!({"command":"companion_status"})).unwrap();
    assert!(hub
        .pairing_approval_preview(&request_id, "other-device")
        .is_err());
    let plan = hub
        .pairing_approval_preview(&request_id, "approval-device")
        .unwrap();
    assert_eq!(plan.kind(), "esp32");
    assert_eq!(plan.companion_id(), "approval-device");
    assert_eq!(plan.name(), "Test Device");
    assert!(!plan.replaces_credential());
    assert!(plan.remaining().as_millis() <= 60_000);
    let display = json!({"requestId":plan.request_id(),"companionId":plan.companion_id(),"name":plan.name(),"kind":plan.kind(),"revision":plan.revision(),"replacesCredential":plan.replaces_credential()}).to_string();
    assert!(!display.contains(&secret));
    assert!(!display.to_lowercase().contains("token"));
    assert_eq!(
        hub.command(&json!({"command":"companion_status"})).unwrap(),
        before
    );
}

#[test]
fn admitted_approval_persists_only_after_admission_and_rejects_stale_plans() {
    let dir = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let anchor = dir.path().join("companion-host-state.dpapi");
    let store = test_support::store(anchor.clone());
    let database = osg_persistence::Database::for_namespace(&anchor).unwrap();
    let hub = Hub::with_storage(Arc::new(store), Arc::new(NullSourceSink)).unwrap();
    let (request_id, _) = begin_pending(&hub, "approval-device", "browser");
    let plan = hub
        .pairing_approval_preview(&request_id, "approval-device")
        .unwrap();
    let before = database.revision("secrets", "companion-host").unwrap();
    assert!(hub
        .pairing_approve_admitted(&plan, || Err("denied".into()))
        .unwrap_err()
        .contains("denied"));
    assert_eq!(
        database.revision("secrets", "companion-host").unwrap(),
        before
    );
    let fresh = hub
        .pairing_approval_preview(&request_id, "approval-device")
        .unwrap();
    let approved = hub.pairing_approve_admitted(&fresh, || Ok(())).unwrap();
    assert_eq!(approved["approved"], true);
    assert!(approved.get("token").is_none());
    assert_eq!(
        database.revision("secrets", "companion-host").unwrap(),
        before + 1
    );
    assert!(hub.pairing_approve_admitted(&plan, || Ok(())).is_err());
}

#[test]
fn approval_rechecks_pending_expiry_at_commit() {
    let hub = Hub::new("approval-host".into(), Arc::new(NullSourceSink));
    let (request_id, _) = begin_pending(&hub, "approval-device", "desktop");
    let plan = hub
        .pairing_approval_preview(&request_id, "approval-device")
        .unwrap();
    hub.tick(plan.expires_at_ms());
    let called = AtomicBool::new(false);
    assert!(hub
        .pairing_approve_admitted(&plan, || {
            called.store(true, Ordering::SeqCst);
            Ok(())
        })
        .is_err());
    assert!(!called.load(Ordering::SeqCst));
}

#[test]
fn existing_installation_replacement_is_reported_and_native_revision_fences_old_plan() {
    let hub = Hub::new("approval-host".into(), Arc::new(NullSourceSink));
    let (first, _) = begin_pending(&hub, "approval-device", "desktop");
    let initial = hub
        .pairing_approval_preview(&first, "approval-device")
        .unwrap();
    hub.pairing_approve_admitted(&initial, || Ok(())).unwrap();
    let (second, _) = begin_pending(&hub, "approval-device", "desktop");
    let replacement = hub
        .pairing_approval_preview(&second, "approval-device")
        .unwrap();
    assert!(replacement.replaces_credential());
    assert!(replacement.revision() > initial.revision());
}
