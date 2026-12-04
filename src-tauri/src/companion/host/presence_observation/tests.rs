use super::*;
#[test]
fn shutdown_joins_worker_after_releasing_presence_mutex() {
    let owner = runtime(None);
    let weak = Arc::downgrade(&owner);
    let wake = Arc::new(NativeWake::default());
    let signal = wake.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let (started, waiting) = std::sync::mpsc::channel();
    let (result, received) = std::sync::mpsc::channel();
    let worker = thread::spawn(move || {
        signal.bind_thread(thread::current()).unwrap();
        let observed = signal.observed();
        started.send(()).unwrap();
        signal.wait_scheduled(observed, None);
        let owner = weak.upgrade().unwrap();
        result
            .send(owner.presence_observation.try_lock().is_ok())
            .unwrap();
    });
    waiting.recv_timeout(Duration::from_secs(2)).unwrap();
    *owner.presence_observation.lock().unwrap() = Some(Observation {
        wake,
        stop,
        worker: Some(worker),
    });
    owner.shutdown();
    assert!(received.recv_timeout(Duration::from_secs(2)).unwrap());
}
#[test]
fn service_initialization_failure_rejects_prepared_ready_roster() {
    let owner = runtime(None);
    let root = crate::test_directory();
    assert!(owner
        .metadata
        .set(super::super::Metadata {
            hub: Hub::new(
                "public".into(),
                Arc::new(osg_companion_service::NullSourceSink)
            ),
            directory: root.path().into()
        })
        .is_ok());
    owner.roster_firmware.lock().unwrap().ensure(root.path());
    let mut projector = Projector::default();
    let mut frames = vec![];
    owner
        .capture_prepared(
            &mut projector,
            &mut |v| {
                frames.push(v);
                Ok(())
            },
            || {
                assert!(owner
                    .services
                    .set(Err("private setup error".into()))
                    .is_ok());
            },
        )
        .unwrap();
    assert!(frames.is_empty());
    assert!(projector.previous.is_none());
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames[0]["ready"], false);
    assert!(!frames[0].to_string().contains("private"));
}
#[test]
fn rejected_preparation_never_mutates_cache_disk_or_projector() {
    let owner = runtime(None);
    let root = crate::test_directory();
    let hub = Hub::new(
        "public-host".into(),
        Arc::new(osg_companion_service::NullSourceSink),
    );
    let (repository, _) = crate::companion_settings::firmware(root.path()).unwrap();
    let saved = json!({"unpaired":{"version":"prior"}});
    repository.save(&saved).unwrap();
    assert!(owner
        .metadata
        .set(super::super::Metadata {
            hub: hub.clone(),
            directory: root.path().into()
        })
        .is_ok());
    owner.roster_firmware.lock().unwrap().ensure(root.path());
    let mut projector = Projector::default();
    let mut emitted = 0;
    owner.capture_prepared(&mut projector,&mut |_|{emitted+=1;Ok(())},||{
        let offer=hub.command(&json!({"command":"companion_pair_offer"})).unwrap();
        hub.handle_wire(json!({"type":"pair","secret":offer["secret"],"companionId":"screen","name":"Public"}),"connection",hub.now_ms());
    }).unwrap();
    assert_eq!(emitted, 0);
    assert!(projector.previous.is_none());
    assert_eq!(projector.revision, 0);
    assert_eq!(
        crate::companion_settings::firmware(root.path()).unwrap().1,
        saved
    );
    let mut candidate = owner.roster_firmware.lock().unwrap().detached();
    let mut fake = json!({"clients":[{"companionId":"unpaired","connected":false}],"instances":[]});
    assert_eq!(
        candidate.reconcile(&mut fake, &[]).unwrap()["unpaired"]["version"],
        "prior"
    );
    owner
        .capture_presence(&mut projector, &mut |_| {
            emitted += 1;
            Ok(())
        })
        .unwrap();
    assert_eq!(emitted, 1);
    assert_eq!(
        crate::companion_settings::firmware(root.path()).unwrap().1,
        json!({})
    );
}
use crate::companion_host::CompanionProvider;
fn runtime(path: Option<std::path::PathBuf>) -> Arc<Runtime> {
    Arc::new(Runtime::new(
        path,
        Arc::new(CompanionProvider::new(Arc::new(|| 1))),
    ))
}
#[test]
fn cached_empty_unknown_failure_and_recovery_do_not_acquire() {
    let root = crate::test_directory();
    let path = root.path().join("absent");
    let owner = runtime(Some(path.clone()));
    let mut projector = Projector::default();
    let mut frames = vec![];
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["ready"], false);
    owner.hydrate_retained_metadata().unwrap();
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["ready"], true);
    let count = frames.len();
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.len(), count);
    *owner.roster_error.lock().unwrap() = Some("C:/PRIVATE/token".into());
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["ready"], false);
    assert!(!frames.last().unwrap().to_string().contains("PRIVATE"));
    *owner.roster_error.lock().unwrap() = None;
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["ready"], true);
    assert!(!path.exists());
    assert!(owner.metadata.get().is_none());
    assert!(owner.services.get().is_none());
    assert!(owner.services.set(Err("private setup error".into())).is_ok());
    owner.capture_presence(&mut projector,&mut |v|{frames.push(v);Ok(())}).unwrap();
    assert_eq!(frames.last().unwrap()["ready"],false);
}
#[test]
fn pairing_revision_is_independent_of_roster_and_errors() {
    let mut source = Projector::default();
    let mut frames = vec![];
    let material = || {
        Ok(Some((
            json!({"clients":[],"pending":[],"instances":[]}),
            json!({}),
            vec![],
        )))
    };
    source
        .deliver(material(), json!({"private":"intent"}), true, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    source
        .deliver(
            Err("private".into()),
            json!({"private":"intent"}),
            false,
            &mut |v| {
                frames.push(v);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(frames[0]["pairingRevision"], frames[1]["pairingRevision"]);
    source
        .deliver(
            material(),
            json!({"private":"replacement"}),
            false,
            &mut |v| {
                frames.push(v);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(frames[2]["pairingRevision"], "2");
    assert!(!frames.iter().any(|f| f.to_string().contains("intent")));
    source.revision = u64::MAX;
    assert!(source
        .deliver(material(), Value::Null, false, &mut |_| Ok(()))
        .is_err());
}
#[test]
fn narrow_pairing_read_is_local_and_inert() {
    let owner = runtime(None);
    let local = owner
        .request(&json!({"command":"companion_pairing_intent","clientId":"local","companion":{}}))
        .unwrap();
    assert_eq!(local, json!({"pairingRequest":null}));
    assert!(owner
        .request_external(
            &json!({"command":"companion_pairing_intent","clientId":"mcp:test","companion":{}})
        )
        .is_err());
    assert!(owner.request(&json!({"command":"companion_pairing_intent","clientId":"local","companion":{"extra":1}})).is_err());
    assert!(owner.services.get().is_none());
    assert!(owner.metadata.get().is_none());
}
#[test]
fn worker_replays_cached_baseline_to_all_existing_audiences_and_retires() {
    let owner = runtime(None);
    let observations = observations::Runtime::new();
    owner.observe_presence(&observations).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(2);
    for audience in ["ui", "browser", "mcp"] {
        let mut reader = observations
            .broker()
            .subscribe(audience, audience, TOPIC)
            .unwrap();
        loop {
            if let Some(frame) = reader.try_recv().unwrap() {
                if frame.payload.is_some_and(|p| p["ready"] == true) {
                    break;
                }
            }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
    }
    assert!(owner.services.get().is_none());
    drop(owner);
}
#[test]
fn committed_metadata_is_read_without_starting_services_and_bad_cache_withdraws() {
    let root = crate::test_directory();
    let owner = runtime(None);
    let hub = Hub::new(
        "public-host".into(),
        Arc::new(osg_companion_service::NullSourceSink),
    );
    assert!(owner
        .metadata
        .set(super::super::Metadata {
            hub,
            directory: root.path().into()
        })
        .is_ok());
    let mut projector = Projector::default();
    let mut frames = vec![];
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["ready"], false);
    owner.roster_firmware.lock().unwrap().ensure(root.path());
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["ready"], true);
    let count = frames.len();
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.len(), count);
    assert!(owner.services.get().is_none());
    assert!(owner
        .services
        .set(Err("private setup failure".into()))
        .is_ok());
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["ready"], false);
}
#[test]
fn cached_hub_pending_credential_and_revoke_commit_are_public_without_tokens() {
    let owner = runtime(None);
    let root = crate::test_directory();
    let hub = Hub::new(
        "public-host".into(),
        Arc::new(osg_companion_service::NullSourceSink),
    );
    let offer = hub
        .command(&json!({"command":"companion_pair_offer"}))
        .unwrap();
    let pending=hub.handle_wire(json!({"type":"pair","secret":offer["secret"],"companionId":"screen","name":"Public screen"}),"connection",hub.now_ms());
    assert_eq!(pending["type"], "pair-pending");
    assert!(owner
        .metadata
        .set(super::super::Metadata {
            hub: hub.clone(),
            directory: root.path().into()
        })
        .is_ok());
    owner.roster_firmware.lock().unwrap().ensure(root.path());
    let mut projector = Projector::default();
    let mut frames = vec![];
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    let first = frames.last().unwrap();
    let key = first["host"]["pending"][0]["key"].clone();
    assert!(key.as_str().unwrap().starts_with("sha256:"));
    assert!(!first
        .to_string()
        .contains(pending["requestId"].as_str().unwrap()));
    assert!(!first
        .to_string()
        .contains(offer["secret"].as_str().unwrap()));
    hub.command(&json!({"command":"companion_pair_approve","requestId":pending["requestId"]}))
        .unwrap();
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(
        frames.last().unwrap()["host"]["clients"][0]["companionId"],
        "screen"
    );
    assert_eq!(frames.last().unwrap()["host"]["pending"][0]["key"], key);
    assert_eq!(frames.last().unwrap()["pairingRevision"], "0");
    hub.command(&json!({"command":"companion_revoke","companionId":"screen"}))
        .unwrap();
    owner
        .capture_presence(&mut projector, &mut |v| {
            frames.push(v);
            Ok(())
        })
        .unwrap();
    assert_eq!(frames.last().unwrap()["host"]["clients"], json!([]));
    assert!(owner.services.get().is_none());
}
#[test]
fn record_wakes_publish_complete_pending_and_preserve_private_pairing_scope() {
    let owner = runtime(None);
    let root = crate::test_directory();
    let hub = Hub::new(
        "public-host".into(),
        Arc::new(osg_companion_service::NullSourceSink),
    );
    assert!(owner
        .metadata
        .set(super::super::Metadata {
            hub: hub.clone(),
            directory: root.path().into()
        })
        .is_ok());
    owner.roster_firmware.lock().unwrap().ensure(root.path());
    let observations = observations::Runtime::new();
    owner.observe_presence(&observations).unwrap();
    let mut reader = observations
        .broker()
        .subscribe("roster", "mcp", TOPIC)
        .unwrap();
    let mut next = |pending: usize| {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(frame) = reader.try_recv().unwrap() {
                if let Some(payload) = frame.payload {
                    if payload["ready"] == true
                        && payload["host"]["pending"].as_array().unwrap().len() == pending
                    {
                        return payload;
                    }
                }
            }
            assert!(std::time::Instant::now() < deadline);
            thread::yield_now();
        }
    };
    next(0);
    let offer = hub
        .command(&json!({"command":"companion_pair_offer"}))
        .unwrap();
    let pending = hub.handle_wire(
        json!({"type":"pair","secret":offer["secret"],"companionId":"screen","name":"Public"}),
        "connection",
        hub.now_ms(),
    );
    let payload = next(1);
    assert!(!payload
        .to_string()
        .contains(pending["requestId"].as_str().unwrap()));
    assert_eq!(payload["pairingReviewable"], false);
    assert_eq!(payload["pairingRevision"], "0");
    owner.shutdown();
    assert!(owner.services.get().is_none());
}
