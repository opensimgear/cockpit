use super::*;

fn assert_public(status: &Value) {
    let keys = status.as_object().unwrap();
    assert!(keys.keys().all(|key| ["settingsRevision", "enabled", "port", "endpoint", "running", "error", "credentials", "protocolVersions", "sdk", "readOnly", "approvedTokenId"].contains(&key.as_str())));
    for credential in status["credentials"].as_array().unwrap() {
        assert_eq!(credential.as_object().unwrap().len(), 4);
        assert!(credential.as_object().unwrap().keys().all(|key| ["id", "name", "scope", "createdAt"].contains(&key.as_str())));
    }
}

#[test]
fn retained_settings_follow_exact_commits_and_exclude_credential_secrets() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = Server::open(manager.clone(), None);
    let broker = manager.observations.broker();
    for audience in ["mcp", "browser"] {
        assert!(broker.subscribe(audience, audience, TOPIC).is_err());
    }
    let mut reader = broker.subscribe("settings-test", "ui", TOPIC).unwrap();
    let baseline = reader.try_recv().unwrap().unwrap();
    assert_eq!(baseline.revision, "1");
    assert_eq!(baseline.payload, Some(server.desktop_status()));
    assert_public(baseline.payload.as_ref().unwrap());
    assert!(reader.try_recv().unwrap().is_none());
    let issued = server.create_credential("Temporary client".into(), "read".into(), 0).unwrap();
    let frame = reader.try_recv().unwrap().unwrap();
    assert_eq!(frame.revision, "2");
    assert_eq!(frame.payload, Some(issued["status"].clone()));
    assert_public(frame.payload.as_ref().unwrap());
    let token = issued["token"].as_str().unwrap();
    let encoded = frame.payload.unwrap().to_string();
    assert!(!encoded.contains(token));
    assert!(!encoded.contains(&crate::mcp_credentials::digest(token)));
    assert!(server.create_credential("Stale".into(), "read".into(), 0).is_err());
    server.desktop_status();
    assert!(reader.try_recv().unwrap().is_none());
    let rotated = server.rotate_credential(issued["credential"]["id"].as_str().unwrap(), 1).unwrap();
    let frame = reader.try_recv().unwrap().unwrap();
    assert_eq!(frame.payload, Some(rotated["status"].clone()));
    assert_eq!(frame.payload.as_ref().unwrap()["settingsRevision"], 2);
    assert_public(frame.payload.as_ref().unwrap());
    let revoked = server.revoke_credential(rotated["credential"]["id"].as_str().unwrap(), 2).unwrap();
    assert_eq!(reader.try_recv().unwrap().unwrap().payload, Some(revoked));
    let mut reopened = broker.subscribe("reopened", "ui", TOPIC).unwrap();
    assert_eq!(reopened.try_recv().unwrap().unwrap().payload, Some(server.desktop_status()));
    assert!(reader.try_recv().unwrap().is_none());
    server.shutdown();
}

#[test]
fn approved_token_observations_expose_only_metadata_and_pending_id() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = Server::open(manager.clone(), None);
    let mut reader = manager.observations.broker().subscribe("approved", "ui", TOPIC).unwrap();
    reader.try_recv().unwrap().unwrap();
    let run = server.start_assistant_run(RunProvider::Embedded, 1).unwrap();
    let caller: Caller = run.into();
    let issued = server.create_credential_approved("Approved client".into(), "read".into(), 0, &caller,
        std::time::Instant::now() + Duration::from_secs(10)).unwrap();
    assert_eq!(issued["tokenDelivery"], "desktop");
    let pending = reader.try_recv().unwrap().unwrap().payload.unwrap();
    assert_public(&pending);
    assert_eq!(pending["approvedTokenId"], issued["credential"]["id"]);
    let revealed = server.take_approved_token(issued["credential"]["id"].as_str().unwrap()).unwrap();
    let collected = reader.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(collected, revealed["status"]);
    assert!(collected.get("approvedTokenId").is_none());
    assert_public(&collected);
    let token = revealed["token"].as_str().unwrap();
    for payload in [&pending, &collected] {
        let encoded = payload.to_string();
        assert!(!encoded.contains(token));
        assert!(!encoded.contains(&crate::mcp_credentials::digest(token)));
    }
    assert!(server.take_approved_token(issued["credential"]["id"].as_str().unwrap()).is_err());
    assert!(reader.try_recv().unwrap().is_none());
    server.shutdown();
}

#[test]
fn explicit_storage_reconciliation_publishes_changes_once_without_polling() {
    let root = crate::test_directory();
    let path = root.path().join("mcp.json");
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let server = Server::open(manager.clone(), Some(path.clone()));
    let mut reader = manager.observations.broker().subscribe("external", "ui", TOPIC).unwrap();
    reader.try_recv().unwrap().unwrap();
    let mut external = Store::open(Some(path));
    let mut changed = external.settings.clone();
    changed.port += 1;
    external.save(changed).unwrap();
    assert!(reader.try_recv().unwrap().is_none(), "external storage changes have no polling producer");
    let refreshed = server.desktop_status();
    assert_eq!(refreshed["settingsRevision"], 1);
    assert_eq!(refreshed["port"], external.settings.port);
    assert_eq!(reader.try_recv().unwrap().unwrap().payload, Some(refreshed));
    server.prepare_settings_observation();
    assert!(reader.try_recv().unwrap().is_none());
    server.shutdown();
}
