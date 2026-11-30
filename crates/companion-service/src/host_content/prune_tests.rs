use super::tests::{database, open, other, publish, upload};
use super::*;

fn request(hub: &Hub) -> Value {
    json!({"command":"companion_prune","clientId":"operator","expectedHostToken":hub.snapshot_token(),"hashes":[],"panelIds":["toggle-native-fixture"]})
}

#[test]
fn approved_prune_binds_arguments_heads_and_current_profile_references() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path()).unwrap();
    let first = upload();
    publish(&hub, first.clone(), true);
    publish(&hub, other(first.clone()), true);
    let value = request(&hub);
    let plan = hub.companion_prune_preview(&value).unwrap();
    assert_eq!(plan.requester(), "operator");
    assert_eq!(plan.removal_count(), 2);
    assert_eq!(plan.head_count(), 1);
    let mut changed = value.clone();
    changed["hashes"] = json!([first["publicationHash"]]);
    assert!(hub
        .companion_prune_admitted(&plan, &changed, || Ok(()))
        .unwrap_err()
        .contains("changed"));
    let db = database(dir.path());
    let profile=serde_json::to_vec(&json!({"profiles":[{"id":"00000000-0000-4000-8000-000000000001","name":"Retain panel","revision":1,"companionAssignments":[{"resourceId":"panel","panelId":"toggle-native-fixture","publicationHash":first["publicationHash"]}]}],"localAssignments":{}})).unwrap();
    db.commit(&[osg_persistence::Change {
        domain: "profiles",
        key: "library",
        expected_revision: 0,
        payload: Some(&profile),
    }])
    .unwrap();
    assert!(hub
        .companion_prune_admitted(&plan, &value, || Ok(()))
        .unwrap_err()
        .contains("changed"));
    let plan = hub.companion_prune_preview(&value).unwrap();
    assert_eq!(plan.removal_count(), 1);
    assert_eq!(
        hub.companion_prune_admitted(&plan, &value, || Ok(()))
            .unwrap()["removed"],
        1
    );
    assert_eq!(open(dir.path()).unwrap().publication_uploads().len(), 1);
}

#[test]
fn cancelled_prune_preserves_content_and_host_token_and_can_be_retried() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path()).unwrap();
    publish(&hub, upload(), true);
    let value = request(&hub);
    let plan = hub.companion_prune_preview(&value).unwrap();
    let token = hub.snapshot_token();
    assert!(hub
        .companion_prune_admitted(&plan, &value, || Err("cancelled".into()))
        .unwrap_err()
        .contains("cancelled"));
    assert_eq!(hub.snapshot_token(), token);
    assert_eq!(hub.publication_uploads().len(), 1);
    assert_eq!(open(dir.path()).unwrap().publication_uploads().len(), 1);
    assert_eq!(
        hub.companion_prune_admitted(&plan, &value, || Ok(()))
            .unwrap()["removed"],
        1
    );
    assert_ne!(hub.snapshot_token(), token);
    assert!(hub.saved_heads().is_empty());
    assert!(hub
        .companion_prune_admitted(&plan, &value, || Ok(()))
        .is_err());
}

#[test]
fn prune_normalizes_protected_arguments_but_rejects_new_heads_requesters_and_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path()).unwrap();
    let upload = upload();
    publish(&hub, upload.clone(), true);
    let mut value = request(&hub);
    value["hashes"] = json!([upload["publicationHash"], upload["publicationHash"]]);
    let plan = hub.companion_prune_preview(&value).unwrap();
    assert_eq!(plan.removal_count(), 0);
    value["hashes"] = json!([upload["publicationHash"]]);
    assert!(hub
        .companion_prune_admitted(&plan, &value, || Err("cancelled".into()))
        .unwrap_err()
        .contains("cancelled"));
    assert_eq!(
        hub.companion_prune_admitted(&plan, &value, || Ok(()))
            .unwrap()["removed"],
        0
    );
    let mut changed = value.clone();
    changed["clientId"] = json!("another");
    assert!(hub
        .companion_prune_admitted(&plan, &changed, || Ok(()))
        .is_err());
    changed = value.clone();
    changed["unexpected"] = json!(true);
    assert!(hub.companion_prune_preview(&changed).is_err());
    changed = value.clone();
    changed["clientId"] = json!("unsafe\nrequester");
    assert!(hub.companion_prune_preview(&changed).is_err());
    changed = value.clone();
    changed["command"] = json!("companion_publish");
    assert!(hub.companion_prune_preview(&changed).is_err());
    changed = value.clone();
    changed["hashes"] = json!(["wrong"]);
    assert!(hub.companion_prune_preview(&changed).is_err());
    changed = value.clone();
    changed["panelIds"] = json!(["unsafe\npanel"]);
    assert!(hub.companion_prune_preview(&changed).is_err());
    changed = value.clone();
    changed["expectedHostToken"] = json!("stale");
    assert!(hub.companion_prune_preview(&changed).is_err());
    hub.inner.lock().unwrap().saved_heads.clear();
    assert!(hub
        .companion_prune_admitted(&plan, &value, || Ok(()))
        .unwrap_err()
        .contains("changed"));
}

#[test]
fn failed_sql_writer_preserves_approved_content_and_never_calls_admission() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path()).unwrap();
    publish(&hub, upload(), true);
    let value = request(&hub);
    let plan = hub.companion_prune_preview(&value).unwrap();
    let token = hub.snapshot_token();
    let db = database(dir.path());
    let lock = osg_persistence::test_support::hold_writer(&db).unwrap();
    let called = std::cell::Cell::new(false);
    assert!(hub
        .companion_prune_admitted(&plan, &value, || {
            called.set(true);
            Ok(())
        })
        .is_err());
    assert!(!called.get());
    assert_eq!(hub.snapshot_token(), token);
    assert_eq!(hub.publication_uploads().len(), 1);
    drop(lock);
    assert_eq!(
        hub.companion_prune_admitted(&plan, &value, || Ok(()))
            .unwrap()["removed"],
        1
    );
}

#[test]
fn large_prune_summary_identifies_the_entire_batch_within_seven_lines() {
    let hub = Hub::new("test-host".into(), Arc::new(NullSourceSink));
    let base = upload();
    for index in 0..7 {
        let mut next = base.clone();
        next["canonicalDocument"] = json!(next["canonicalDocument"].as_str().unwrap().replace(
            "\"title\":\"Toggle\"",
            &format!("\"title\":\"Toggle {index}\"")
        ));
        next["publicationHash"] = json!(format!(
            "sha256:{}",
            hash(next["canonicalDocument"].as_str().unwrap().as_bytes())
        ));
        next["capabilityFingerprint"] = Value::Null;
        publish(&hub, next, true);
    }
    let plan = hub.companion_prune_preview(&request(&hub)).unwrap();
    let summary = plan.summary();
    assert_eq!(plan.removal_count(), 7);
    assert_eq!(summary.lines().count(), 7);
    assert!(summary.contains("2 additional revisions in this batch."));
    assert!(summary.contains("7 retained panel revisions and 1 saved heads"));
}
