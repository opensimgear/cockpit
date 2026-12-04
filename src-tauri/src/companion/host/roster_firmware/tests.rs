use super::*;
#[test]
fn connected_browser_and_profileless_screen_never_create_firmware_descriptors() {
    let root = crate::test_directory();
    let mut cache = Cache::default();
    cache.ensure(root.path());
    let mut host = json!({"clients":[{"companionId":"browser","name":"Browser","kind":"browser","connected":true,"sessionConnected":true,"transports":["network"]},
        {"companionId":"screen","name":"Screen","kind":"esp32","connected":true,"sessionConnected":true,"transports":["network"]}],"instances":[],"pending":[]});
    let firmware = cache.reconcile(&mut host, &[]).unwrap();
    assert_eq!(firmware, json!({}));
    assert_eq!(cache.value, json!({}));
    assert_eq!(
        crate::companion_settings::firmware(root.path()).unwrap().1,
        json!({})
    );
    let public = super::super::roster_projection::public(host, firmware, &[], false, 0).unwrap();
    assert_eq!(public["host"]["clients"].as_array().unwrap().len(), 2);
    assert_eq!(public["host"]["clients"][0]["companionId"], "browser");
    assert_eq!(public["firmware"], json!({}));
}
#[test]
fn accepted_cache_save_failure_is_retained_and_cannot_claim_durability() {
    let root = crate::test_directory();
    let mut cache = Cache::default();
    cache.ensure(root.path());
    let mut candidate = cache.detached();
    candidate.value = json!({"one":{"version":"accepted"}});
    let (writer, _) = crate::companion_settings::firmware(root.path()).unwrap();
    writer
        .save(&json!({"newer":{"version":"external"}}))
        .unwrap();
    assert!(cache.accept(candidate));
    assert!(cache.persist().is_err());
    assert!(cache.reconcile(&mut json!({"clients":[]}), &[]).is_err());
    assert_eq!(
        crate::companion_settings::firmware(root.path()).unwrap().1,
        json!({"newer":{"version":"external"}})
    );
}
#[test]
fn cached_firmware_fallback_usb_reconciliation_and_revoke_are_durable() {
    let root = crate::test_directory();
    let (repository, _) = crate::companion_settings::firmware(root.path()).unwrap();
    repository.save(&json!({"one":{"version":"old","profile":"unrecognized","connectionMode":"serial"},"revoked":{"version":"private"}})).unwrap();
    let mut cache = Cache::default();
    assert!(!cache.ready());
    cache.ensure(root.path());
    assert!(cache.ready());
    let mut host = json!({"clients":[{"companionId":"one","kind":"esp32","connected":false}],"instances":[],"pending":[]});
    let saved = cache.reconcile(&mut host, &[]).unwrap();
    assert_eq!(saved["one"]["version"], "old");
    assert!(saved.get("revoked").is_none());
    let usb = json!({"connected":true,"device":{"companionId":"one","firmwareVersion":"new","boardProfile":"unrecognized","connectionMode":"serial"}});
    let value = cache.reconcile(&mut host, &[usb]).unwrap();
    assert_eq!(value["one"]["version"], "new");
    assert_eq!(
        crate::companion_settings::firmware(root.path()).unwrap().1["one"]["version"],
        "new"
    );
    cache.ensure(root.path());
    assert_eq!(cache.value["one"]["version"], "new");
    host["clients"] = json!([]);
    assert_eq!(cache.reconcile(&mut host, &[]).unwrap(), json!({}));
}
#[test]
fn cache_error_remains_distinct_from_empty() {
    let mut cache = Cache {
        loaded: true,
        error: Some("private storage path".into()),
        ..Cache::default()
    };
    assert!(cache.reconcile(&mut json!({"clients":[]}), &[]).is_err());
    cache.error = None;
    cache.value = json!(null);
    assert!(cache.reconcile(&mut json!({"clients":[]}), &[]).is_err());
}
#[test]
fn reported_renderer_metadata_persists_without_explicit_status() {
    let profiles: Value = serde_json::from_str(include_str!(
        "../../../../../apps/companion-esp32/test/render-profiles.json"
    ))
    .unwrap();
    let profile = profiles["valid"][0].clone();
    let root = crate::test_directory();
    let mut cache = Cache::default();
    cache.ensure(root.path());
    let mut host = json!({"clients":[{"companionId":"one","kind":"esp32","connected":true,"renderProfile":profile}]});
    let value = cache.reconcile(&mut host, &[]).unwrap();
    assert_eq!(value["one"]["renderProfile"], profile);
    assert!(value["one"]["width"].is_number());
    assert!(host["clients"][0]["screen"].is_object());
    assert_eq!(
        crate::companion_settings::firmware(root.path()).unwrap().1["one"]["renderProfile"],
        profile
    );
    host["clients"][0]["renderProfile"] = Value::Null;
    assert!(cache.reconcile(&mut host, &[]).unwrap()["one"]
        .get("renderProfile")
        .is_none());
    let usb = json!({"device":{"companionId":"one","firmwareVersion":profile["firmwareVersion"],"boardProfile":profile["boardProfile"]}});
    cache.value["one"]["renderProfile"] = profile.clone();
    host["clients"][0]["connected"] = json!(false);
    assert_eq!(
        cache.reconcile(&mut host, &[usb]).unwrap()["one"]["renderProfile"],
        profile
    );
}
