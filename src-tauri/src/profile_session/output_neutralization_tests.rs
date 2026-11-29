//! Native neutralization remains idempotent while preparation renews its lease.
use super::*;

fn assert_prepared_traffic(driver: &Arc<Mutex<DriverState>>) {
    // Snapshot before asserting: an observation failure must not poison the
    // fixture state while the live Session unwinds through Stop/Release.
    let effects: Vec<_> = driver
        .lock()
        .unwrap()
        .messages
        .iter()
        .filter(|(_, message)| !matches!(message, Message::Renew { .. }))
        .cloned()
        .collect();
    assert!(
        matches!(effects.as_slice(), [(_, Message::Start { .. })]),
        "Preparation produced output effects: {effects:?}"
    );
}

#[test]
fn actual_native_host_can_neutralize_an_already_stopped_session_repeatedly() {
    use crate::game_discovery::{Platform, ProcessIdentity};
    struct NoGame;
    impl Platform for NoGame {
        fn catalogue(&self, _: &BTreeMap<String, String>) -> Vec<serde_json::Value> {
            vec![]
        }
        fn validate(&self, _: &str, _: &str) -> Result<(), String> {
            Err("No game".into())
        }
        fn launch(&self, _: &serde_json::Value) -> Result<ProcessIdentity, String> {
            panic!("No launch")
        }
        fn find(&self, _: &serde_json::Value) -> Result<Option<ProcessIdentity>, String> {
            Ok(None)
        }
        fn alive(&self, _: &ProcessIdentity) -> Result<bool, String> {
            Ok(false)
        }
    }
    let directory = crate::test_directory();
    let resources = Arc::new(crate::profile_resources::Runtime::new(
        None,
        Arc::new(|_| vec![]),
        false,
    ));
    resources.refresh_native().unwrap();
    let controllers = Arc::new(osg_controller_input::ControllerService::new(None, false));
    let games = Arc::new(crate::games::GamesRuntime::test_runtime(
        Arc::new(|_| panic!("No physical cleanup I/O")),
        crate::games::Paths {
            installations: directory.path().join("installations.json"),
            provider_setup: directory.path().join("setup.json"),
            recovery: directory.path().join("games-recovery.json"),
        },
        Arc::new(NoGame),
    ));
    let companions = Arc::new(crate::companion_host::Runtime::new(
        None,
        Arc::new(osg_mapping_host::companions::CompanionProvider::new(
            Arc::new(|| 0),
        )),
    ));
    let mut host = NativeProfileHost::new(
        resources.clone(),
        controllers.clone(),
        games.clone(),
        companions.clone(),
        Arc::new(crate::gateways::ProfilePanelIo::empty()),
        false,
        Arc::new(AtomicU64::new(7)),
    );
    let mut candidate = candidate(1);
    candidate.stage = Some(
        NativeProfileHost::stage(
            &resources,
            &games,
            &companions,
            controllers.clone(),
            false,
            &candidate,
        )
        .unwrap(),
    );
    let owner = owner(&candidate);
    host.prepare(&candidate, &owner).unwrap();
    let (factory, driver) = factory();
    let binding = output::bindings(
        &[controller("combined", 0)],
        &[driver.lock().unwrap().slot.clone()],
    )
    .unwrap()
    .remove(0);
    let session = start(
        &factory,
        directory.path().join("owned-output.json"),
        &owner,
        binding.clone(),
    );
    {
        let state = host.run(&owner).unwrap();
        state.output = Some(session);
        state.bindings = vec![binding.clone()];
        state.recording = held(&owner, &binding);
    }
    let mut run = run(&candidate, owner.clone());
    run.receipts.push(Receipt {
        kind: "virtual-output".into(),
        resource_id: "virtual-output".into(),
        state: json!({"journal": output::journal_name(&owner).unwrap()}),
    });
    // Exercise the legitimate renewal which slower native storage triggers.
    std::thread::sleep(Duration::from_micros(RENEW_US));
    host.set_authority(Some(&owner)).unwrap();
    let renewed = driver
        .lock()
        .unwrap()
        .messages
        .iter()
        .any(|(_, message)| matches!(message, Message::Renew { .. }));
    assert!(
        renewed,
        "The fixture must exercise the legitimate authority heartbeat"
    );
    let source = HandoffSource {
        run: run.clone(),
        admission_epoch: 7,
        output: host.output_handoff(&run, 7).unwrap(),
    };
    let mut incoming = super::candidate(2);
    let layout = controller("combined", 1234).layout;
    let ports = layout
        .buttons
        .iter()
        .cloned()
        .chain(layout.axes.iter().map(|axis| axis.port_id.clone()))
        .chain(layout.hats.iter().cloned())
        .map(|id| osg_profiles::Port {
            name: id.clone(),
            direction: osg_profiles::Direction::Input,
            contract: layout.virtual_port_contract(&id).unwrap(),
            id,
        })
        .collect();
    incoming
        .document
        .virtual_outputs
        .push(osg_profiles::VirtualOutput {
            id: "combined".into(),
            name: "Combined".into(),
            required: true,
            layout,
            ports,
        });
    // A received sample is already stale if the query itself consumed the
    // lease. Native staging must carry that start, never retimestamp receipt.
    let stale = NativeProfileHost::stage_internal(
        &resources,
        &games,
        &companions,
        controllers.clone(),
        true,
        &incoming,
        Some(run.clone()),
        Some(source.clone()),
        None,
        &|| Ok(vec![driver.lock().unwrap().slot.clone()]),
        &|ids| {
            assert_eq!(ids, &[3]);
            Ok((
                vec![driver.lock().unwrap().slot.clone()],
                Instant::now() - Duration::from_micros(LEASE_US),
            ))
        },
    );
    let stale_error = stale.unwrap_err();
    assert!(stale_error.contains("inspection expired"));
    assert!(stale_error.contains("phase=stage sampleAgeUs="));
    assert!(host.run(&owner).unwrap().output.as_ref().unwrap().active());
    assert_prepared_traffic(&driver);
    let inspections = AtomicU64::new(0);
    let sample_started = std::cell::Cell::new(None);
    let startup_started = Instant::now();
    incoming.stage = Some(
        NativeProfileHost::stage_internal(
            &resources,
            &games,
            &companions,
            controllers,
            true,
            &incoming,
            Some(run.clone()),
            Some(source),
            None,
            &|| {
                inspections.fetch_add(1, Ordering::SeqCst);
                Ok(vec![driver.lock().unwrap().slot.clone()])
            },
            &|ids| {
                assert_eq!(ids, &[3]);
                // This is an injected readiness delay, not a driver operation.
                // The low-level process test separately proves real readiness
                // and nonce-query ordering. Only the actual sample is fresh.
                std::thread::sleep(Duration::from_micros(LEASE_US + 50_000));
                let observed = Instant::now();
                sample_started.set(Some(observed));
                inspections.fetch_add(1, Ordering::SeqCst);
                Ok((vec![driver.lock().unwrap().slot.clone()], observed))
            },
        )
        .unwrap(),
    );
    assert_eq!(inspections.load(Ordering::SeqCst), 2);
    assert!(
        sample_started
            .get()
            .unwrap()
            .duration_since(startup_started)
            >= Duration::from_micros(LEASE_US)
    );
    let incoming_owner = RunOwner {
        session: uuid::Uuid::new_v4().to_string(),
        generation: 2,
        profile_revision: 2,
        ..owner.clone()
    };
    let prepared = host.prepare(&incoming, &incoming_owner).unwrap();
    // A compatible captured Windows backend is admitted independently of build
    // flags. Preparation still cannot acquire or start an incoming feeder.
    assert_eq!(
        prepared.admission.blockers.is_empty(),
        osg_mapping_host::service::LIVE_OUTPUT_QUALIFIED
    );
    assert!(host.run(&incoming_owner).unwrap().output.is_none());
    assert_prepared_traffic(&driver);
    assert_eq!(host.run(&incoming_owner).unwrap().bindings[0].slot, 3);
    assert_eq!(
        host.run(&incoming_owner)
            .unwrap()
            .output_handoff
            .as_ref()
            .unwrap()
            .observed,
        sample_started.get().unwrap()
    );
    // Delayed admission cannot reinterpret an old sample as current. It must
    // reject before outgoing neutralization or any incoming worker effect.
    let observed = host
        .run(&incoming_owner)
        .unwrap()
        .output_handoff
        .as_ref()
        .unwrap()
        .observed;
    host.run(&incoming_owner)
        .unwrap()
        .output_handoff
        .as_mut()
        .unwrap()
        .observed -= Duration::from_micros(LEASE_US);
    let stale_capture = host
        .capture(&prepared, &incoming_owner, Some(&run))
        .unwrap_err();
    assert!(stale_capture.contains("inspection expired"));
    assert!(stale_capture.contains("phase=capture sampleAgeUs="));
    assert!(host.run(&owner).unwrap().output.as_ref().unwrap().active());
    assert!(host.run(&incoming_owner).unwrap().output.is_none());
    assert_prepared_traffic(&driver);
    host.run(&incoming_owner)
        .unwrap()
        .output_handoff
        .as_mut()
        .unwrap()
        .observed = observed;
    host.capture(&prepared, &incoming_owner, Some(&run))
        .unwrap();
    assert!(host.run(&owner).unwrap().output.as_ref().unwrap().active());
    assert!(host.run(&incoming_owner).unwrap().output.is_none());
    assert_prepared_traffic(&driver);
    host.neutralize(&run).unwrap();
    // Later Overrides validation must not require the old, now-stopped worker.
    host.run(&incoming_owner)
        .unwrap()
        .output_handoff
        .as_mut()
        .unwrap()
        .observed -= Duration::from_micros(LEASE_US);
    host.validate_prepared(&prepared, &incoming_owner).unwrap();
    host.neutralize(&run).unwrap();
    host.neutralize(&run).unwrap();
    let output = host.run(&owner).unwrap().output.as_mut().unwrap();
    assert!(!output.active());
    assert!(!output.recovery_required());
    assert!(output.handoff_snapshot().unwrap().is_none());
    let s = driver.lock().unwrap();
    assert_eq!(
        s.messages
            .iter()
            .filter(|(_, m)| matches!(m, Message::Start { .. }))
            .count(),
        1
    );
    assert_eq!(
        s.messages
            .iter()
            .filter(|(_, m)| matches!(m, Message::Report { .. }))
            .count(),
        1
    );
    assert_eq!(
        s.messages
            .iter()
            .filter(|(_, m)| matches!(m, Message::Stop { .. }))
            .count(),
        1
    );
    assert_eq!(
        s.calls.iter().filter(|c| c.starts_with("release:")).count(),
        1
    );
    assert_eq!(s.slot.status, SlotStatus::Free);
}

#[test]
fn observation_panic_preserves_output_cleanup() {
    let directory = crate::test_directory();
    let (factory, driver) = factory();
    let owner = owner(&candidate(1));
    let binding = output::bindings(
        &[controller("combined", 0)],
        &[driver.lock().unwrap().slot.clone()],
    )
    .unwrap()
    .remove(0);
    let session = start(
        &factory,
        directory.path().join("output.json"),
        &owner,
        binding,
    );
    let observed = driver.clone();
    let panic = std::panic::catch_unwind(move || {
        let _guard = observed.lock().unwrap();
        panic!("Injected assertion while observing the driver");
    });
    assert!(panic.is_err());
    drop(session);
    let state = driver
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(state.slot.status, SlotStatus::Free);
    assert!(state
        .messages
        .iter()
        .any(|(_, message)| matches!(message, Message::Stop { .. })));
    assert!(state.calls.iter().any(|call| call.starts_with("release:")));
}
