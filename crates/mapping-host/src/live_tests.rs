include!("live_tests/fixture.rs");
#[path = "live_game_tests.rs"]
mod games;
#[path = "live_script_tests.rs"]
mod scripts;

#[test]
fn fixture_setup_pause_does_not_consume_the_test_owned_feeder_lease() {
    let (service, _root, profile, _, state) = setup();
    service
        .request(&json!({"command":"mapping_virtual_enable","enabled":true}))
        .unwrap();
    service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .unwrap();
    {
        // Process bootstrap, durable setup and taskkill may hold up the host
        // longer than a lease. Those unrelated waits do not advance fixture time.
        let mut router = service.router.lock().unwrap();
        std::thread::sleep(Duration::from_micros(
            osg_virtual_controller::feeder::LEASE_US + 50_000,
        ));
        router
            .stop_result()
            .expect("Test setup scheduling must not expire its controlled feeder lease");
    }
    assert!(state.lock().unwrap().stop_failures.is_empty());
    assert!(state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|call| call == "release:1"));
    service.shutdown();
}

#[test]
fn qualified_fixture_requires_opt_in_and_delivers_edges_without_ui_polling() {
    let (service, _root, profile, assignments, state) = setup();
    assert!(service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .unwrap_err()
        .contains("Enable"));
    assert_eq!(state.lock().unwrap().spawns, 0);
    service
        .request(&json!({"command":"mapping_virtual_enable","enabled":true}))
        .unwrap();
    let run = service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .unwrap();
    assert_eq!(run["preview"]["mode"], BACKEND);
    for command in [
        "mapping_preview_start",
        "mapping_virtual_start",
        "mapping_virtual_recover",
    ] {
        assert!(service
            .request(&json!({"command":command,"profileId":profile.id}))
            .is_err());
    }
    for pressed in [true, false, true, false] {
        service.request(&json!({"command":"mapping_simulate","token":run["token"],"source":assignments[0].source,
            "changes":[{"control":"trigger","value":{"kind":"button","value":pressed}}]})).unwrap();
    }
    // This one host-level cadence check advances feeder time independently of
    // Renew, after all bootstrap/edge setup. No UI call may keep the lease alive.
    {
        let _router = service.router.lock().unwrap();
        let mut state = state.lock().unwrap();
        state.renewals.clear();
        state.cadence_clock = Some(Instant::now());
    }
    std::thread::sleep(Duration::from_millis(330));
    {
        let router = service.router.lock().unwrap();
        let mut state = state.lock().unwrap();
        let elapsed = state.cadence_clock.take().unwrap().elapsed().as_micros() as u64;
        let end = state.now_us + elapsed;
        let mut checkpoints = vec![state.now_us];
        checkpoints.extend(state.renewals.iter().copied());
        checkpoints.push(end);
        assert!(
            checkpoints.len() > 2,
            "No native lease renewal without UI polling"
        );
        for gap in checkpoints.windows(2) {
            assert!(
                gap[1] - gap[0] < osg_virtual_controller::feeder::LEASE_US,
                "Native idle renewal missed the 250 ms lease: {checkpoints:?}"
            );
        }
        assert_eq!(router.status()["mode"], BACKEND);
        state.now_us = end;
    }
    assert_eq!(
        service
            .request(&json!({"command":"mapping_status"}))
            .unwrap()["mode"],
        BACKEND
    );
    let calls = state.lock().unwrap().calls.clone();
    let edges: Vec<_> = calls
        .iter()
        .filter(|c| c.starts_with("submit:1:"))
        .cloned()
        .collect();
    assert!(
        edges
            .windows(4)
            .any(|w| w == ["submit:1:1", "submit:1:0", "submit:1:1", "submit:1:0"]),
        "{edges:?}"
    );
    service
        .request(&json!({"command":"mapping_virtual_enable","enabled":false}))
        .unwrap();
    assert_eq!(
        service
            .request(&json!({"command":"mapping_status"}))
            .unwrap()["running"],
        false
    );
    assert!(state.lock().unwrap().calls.iter().any(|c| c == "release:2"));
    service
        .request(&json!({"command":"mapping_virtual_recover"}))
        .unwrap();
    service.shutdown();
}
#[test]
fn child_death_stops_mapping_and_preserves_explicit_recovery_failure() {
    let (service, _root, profile, _assignments, state) = setup();
    service
        .request(&json!({"command":"mapping_virtual_enable","enabled":true}))
        .unwrap();
    service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .unwrap();
    {
        let mut state = state.lock().unwrap();
        state.dead = true;
        state.blocked_recovery = true;
    }
    let status = wait_for(&service, |s| s["recoveryRequired"] == true);
    assert_eq!(status["running"], false);
    assert!(status["fault"]
        .as_str()
        .unwrap()
        .contains("requires attention"));
    assert!(service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .is_err());
    assert!(service
        .request(&json!({"command":"mapping_virtual_recover"}))
        .is_err());
    {
        let mut state = state.lock().unwrap();
        state.dead = false;
        state.blocked_recovery = false;
    }
    service
        .request(&json!({"command":"mapping_virtual_recover"}))
        .unwrap();
    let status = service
        .request(&json!({"command":"mapping_status"}))
        .unwrap();
    assert_eq!(status["running"], false);
    assert_eq!(status["recoveryRequired"], false);
    service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .unwrap();
    service.request(&json!({"command":"mapping_stop"})).unwrap();
    service.shutdown();
}
#[test]
fn unavailable_slots_and_changed_profiles_cannot_replace_workspace_or_hide_devices() {
    let (service, root, mut profile, _assignments, state) = setup();
    service
        .request(&json!({"command":"mapping_virtual_enable","enabled":true}))
        .unwrap();
    assert!(service
        .request(&json!({"command":"mapping_virtual_recover"}))
        .is_err());
    state.lock().unwrap().busy = true;
    assert!(service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .is_err());
    assert!(state.lock().unwrap().calls.is_empty());
    state.lock().unwrap().busy = false;
    profile.targets[0].layout.buttons += 1;
    Store::new(root.path().into()).save(&profile).unwrap();
    let spawns = state.lock().unwrap().spawns;
    assert!(service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .is_err());
    assert_eq!(state.lock().unwrap().spawns, spawns);
    profile.targets[0].layout.buttons -= 1;
    profile.requirements.device_hiding = true;
    Store::new(root.path().into()).save(&profile).unwrap();
    assert!(service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .unwrap_err()
        .contains("hiding"));
    assert_eq!(state.lock().unwrap().spawns, spawns);
    service.shutdown();
}

#[test]
fn disabling_stays_disabled_when_stop_recovery_reports_a_failure() {
    let (service, root, profile, _, state) = setup();
    service
        .request(&json!({"command":"mapping_virtual_enable","enabled":true}))
        .unwrap();
    service
        .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
        .unwrap();
    {
        let mut state = state.lock().unwrap();
        state.failed_stop = true;
        state.blocked_recovery = true;
    }
    assert!(service
        .request(&json!({"command":"mapping_virtual_enable","enabled":false}))
        .is_err());
    let status = service
        .request(&json!({"command":"mapping_status"}))
        .unwrap();
    assert_eq!(status["running"], false);
    assert_eq!(status["virtualDevices"]["enabled"], false);
    assert_eq!(status["recoveryRequired"], true);
    assert!(
        !crate::settings::Settings::open(Some(root.path().join("local-settings.json")))
            .value
            .virtual_devices
    );
    service.shutdown();
}

#[test]
fn restart_status_recovery_and_ambiguous_acknowledgement_never_resume_mapping() {
    use osg_virtual_controller::output_journal::{Phase, Store as RecoveryStore};
    let (service, root, profile, _, state) = setup();
    let path = root.path().join("output-recovery.json");
    let bindings = service.settings.lock().unwrap().value.targets[&profile.id].clone();
    let run = RunToken {
        session: uuid::Uuid::new_v4().to_string(),
        generation: Counter(1),
    };
    let mut journal = RecoveryStore::open(path.clone()).unwrap();
    journal.begin(run.clone(), bindings.clone()).unwrap();
    drop(journal);
    let status = service
        .request(&json!({"command":"mapping_status"}))
        .unwrap();
    assert_eq!(status["outputRecovery"]["phase"], "intent");
    assert!(service
        .request(&json!({"command":"mapping_virtual_recover"}))
        .is_err());
    assert!(service
        .request(&json!({"command":"mapping_virtual_acknowledge"}))
        .is_err());
    assert!(service
        .request(&json!({"command":"mapping_virtual_acknowledge","token":{}}))
        .is_err());
    assert_eq!(state.lock().unwrap().spawns, 0);
    service
        .request(&json!({"command":"mapping_preview_start","profileId":profile.id}))
        .unwrap();
    service.request(&json!({"command":"mapping_stop"})).unwrap();
    service
        .request(&json!({"command":"mapping_virtual_acknowledge","token":run}))
        .unwrap();
    let mut journal = RecoveryStore::open(path.clone()).unwrap();
    journal.begin(run.clone(), bindings).unwrap();
    journal.transition(Phase::Confirmed).unwrap();
    drop(journal);
    service
        .request(&json!({"command":"mapping_virtual_recover"}))
        .unwrap();
    let status = service
        .request(&json!({"command":"mapping_status"}))
        .unwrap();
    assert_eq!(status["running"], false);
    assert_eq!(status["outputRecovery"]["required"], false);
    assert!(state
        .lock()
        .unwrap()
        .calls
        .iter()
        .any(|c| c == "submit:1:0"));
    osg_persistence::test_support::write_evidence(&path, "recovery-output", Some(b"corrupt"))
        .unwrap();
    assert!(service
        .request(&json!({"command":"mapping_status"}))
        .unwrap()["outputRecovery"]["error"]
        .is_string());
    service
        .request(&json!({"command":"mapping_preview_start","profileId":profile.id}))
        .unwrap();
    service.shutdown();
}

#[test]
fn unqualified_startup_keeps_restart_recovery_and_acknowledgement_behind_qualification() {
    let root = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    let service = Service::with_output(
        Arc::new(ControllerService::new(None, false)),
        Some(root.path().into()),
        Arc::new(|| panic!("no inspection on recovery gate")),
        Arc::new(|| panic!("no output on recovery gate")),
        false,
    );
    for command in [
        "mapping_virtual_recover",
        "mapping_virtual_acknowledge",
        "mapping_virtual_start",
    ] {
        assert_eq!(
            service.request(&json!({"command":command})).unwrap_err(),
            QUALIFICATION
        );
    }
    assert_eq!(
        service
            .request(&json!({"command":"mapping_status"}))
            .unwrap()["outputRecovery"]["required"],
        false
    );
    assert!(!root.path().join("output-recovery.json").exists());
    assert!(!root.path().join("output-recovery.lock").exists());
}
