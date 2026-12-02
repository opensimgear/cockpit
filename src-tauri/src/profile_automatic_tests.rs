use super::*;

#[test]
fn automatic_control_wakes_reconciliation_after_the_last_guard_exits() {
    let policy = Runtime::new(None);
    let before = policy.wake.observed();
    let first = policy.begin_control("profile_selection_mode").unwrap();
    let second = policy.begin_control("profile_apply").unwrap();
    drop(first);
    assert!(policy.pending());
    assert_eq!(policy.wake.observed(), before);
    drop(second);
    assert!(!policy.pending());
    let finished = policy.wake.observed();
    assert_ne!(finished, before);
    policy.retry_event();
    assert_ne!(policy.wake.observed(), finished);
}

#[test]
fn idle_automatic_selection_waits_for_source_changes() {
    let fixture = Fixture::new();
    mode(&fixture.manager, "automatic");
    let now = Instant::now();
    assert_eq!(
        fixture.manager.automatic_reconciliation_wait(now, now),
        None
    );
}
use crate::game_discovery::{Platform, ProcessIdentity};
use std::{
    collections::BTreeMap,
    sync::{atomic::AtomicUsize, Barrier},
    time::{Duration, Instant},
};

struct NoPorts;
impl Provider for NoPorts {
    fn ports(&self) -> Result<Vec<PortInfo>, String> {
        Ok(vec![])
    }
    fn adapter(&self, _: &str) -> Arc<dyn Adapter> {
        panic!("Automatic empty profiles must not open device endpoints")
    }
}
#[derive(Default)]
struct Games {
    processes: Mutex<BTreeMap<String, ProcessIdentity>>,
    invalid: AtomicBool,
    scans: AtomicUsize,
}
fn executable(id: &str) -> String {
    format!("C:\\Games\\{id}\\game.exe")
}
impl Platform for Games {
    fn catalogue(&self, _: &BTreeMap<String, String>) -> Vec<Value> {
        ["dcs","assetto-corsa-rally","x-plane-11","x-plane-12"].iter().map(|id|json!({"id":id,"name":id,"installed":true,"processMonitoringSupported":true,"launchSupported":true,"executable":executable(id)})).collect()
    }
    fn validate(&self, id: &str, path: &str) -> Result<(), String> {
        if !self.invalid.load(Ordering::Acquire) && path == executable(id) {
            Ok(())
        } else {
            Err("Native installation changed".into())
        }
    }
    fn launch(&self, _: &Value) -> Result<ProcessIdentity, String> {
        Err("Launch is outside these watcher/admission fixtures".into())
    }
    fn find(&self, game: &Value) -> Result<Option<ProcessIdentity>, String> {
        self.scans.fetch_add(1, Ordering::Relaxed);
        Ok(self
            .processes
            .lock()
            .unwrap()
            .get(game["id"].as_str().unwrap())
            .cloned())
    }
    fn alive(&self, identity: &ProcessIdentity) -> Result<bool, String> {
        Ok(self
            .processes
            .lock()
            .unwrap()
            .values()
            .any(|process| process == identity))
    }
}
struct Fixture {
    manager: GatewayManager,
    games: Arc<Games>,
    directory: tempfile::TempDir,
}
impl Fixture {
    fn new() -> Self {
        Self::with_legacy_stop(false)
    }
    fn with_legacy_stop(legacy_stop: bool) -> Self {
        Self::with_options(legacy_stop, false)
    }
    fn with_vehicle_catalogues() -> Self {
        Self::with_options(false, true)
    }
    fn with_options(legacy_stop: bool, vehicle_catalogues: bool) -> Self {
        let mut manager = GatewayManager::with_provider(Arc::new(NoPorts));
        let directory = crate::test_directory();
        let games = Arc::new(Games::default());
        let fixture_metadata_path = directory.path().join("games.json");
        let paths = crate::games::Paths {
            installations: fixture_metadata_path.with_extension("installations-v1.json"),
            provider_setup: fixture_metadata_path.with_extension("integration-setup.json"),
            recovery: fixture_metadata_path.with_extension("recovery.json"),
        };
        if vehicle_catalogues {
            // Vehicle tabs register their own authoring catalogues even when
            // this constant-only fixture never acquires simulator telemetry.
            // Keep all setup files private to this test's temporary directory.
            let target = directory.path().join("DCS");
            std::fs::create_dir(&target).unwrap();
            crate::dcs_setup::fixture_module(&target);
            std::fs::write(
                target.join("Scripts/Export.lua"),
                b"dofile(lfs.writedir() .. [[Scripts\\DCS-BIOS\\BIOS.lua]])\n",
            )
            .unwrap();
            crate::dcs_setup::fixture_exports(&target);
            let catalogue = target.join("Scripts/DCS-BIOS/doc/json");
            let aliases_path = catalogue.join("AircraftAliases.json");
            let mut aliases =
                crate::dcs_bios::read_json(&aliases_path, crate::dcs_bios::MAX_DOCUMENT).unwrap();
            aliases["FA-18C_hornet"] = json!(["A-10C"]);
            aliases["F-16C_50"] = json!(["A-10C"]);
            std::fs::write(aliases_path, serde_json::to_vec(&aliases).unwrap()).unwrap();
            std::fs::write(&paths.provider_setup, serde_json::to_vec(&json!({"schemaVersion":1,"games":{"dcs":{"userFolder":target,"connection":crate::game_integration_setup::dcs_connection(&catalogue),"aircraftModule":"A-10C"}}})).unwrap()).unwrap();
            crate::persistence::test_support::record(
                &paths.provider_setup,
                "games",
                "setup",
                &std::fs::read(&paths.provider_setup).unwrap(),
            );
        }
        manager.games = Arc::new(crate::games::GamesRuntime::test_runtime(
            Arc::new(|request| {
                assert_eq!(
                    request["command"], "integration_get_state",
                    "No provider or device output is authorized by this fixture"
                );
                json!({"ok":true,"state":{"integration":{"running":false}}})
            }),
            paths,
            games.clone(),
        ));
        let resources = manager.profile_resources.clone();
        let runtime_games = manager.games.clone();
        let companions = manager.companion_host.clone();
        let controllers = manager.controllers.clone();
        manager.profile_prepare = Arc::new(move |candidate| {
            crate::profile_session_host::NativeProfileHost::stage(
                &resources,
                &runtime_games,
                &companions,
                controllers.clone(),
                false,
                candidate,
            )
        });
        let host = crate::profile_session_host::NativeProfileHost::new(
            manager.profile_resources.clone(),
            manager.controllers.clone(),
            manager.games.clone(),
            manager.companion_host.clone(),
            manager.profile_panels.clone(),
            false,
            manager.profile_admission_epoch.clone(),
        );
        if legacy_stop {
            std::fs::write(
                directory.path().join("session.json"),
                br#"{"schemaVersion":1,"paused":true,"active":null,"pending":null}"#,
            )
            .unwrap();
        }
        manager.profile_session = Arc::new(Mutex::new(crate::profile_session::Coordinator::new(
            host,
            Some(directory.path().join("session.json")),
        )));
        Self {
            manager,
            games,
            directory,
        }
    }
    fn process(&self, id: &str, epoch: u64) {
        self.games.processes.lock().unwrap().insert(
            id.into(),
            ProcessIdentity {
                pid: 42,
                path: executable(id),
                epoch,
            },
        );
    }
    fn wait_game(&self, id: &str) {
        let deadline = Instant::now() + Duration::from_secs(4);
        while !self
            .manager
            .games
            .profile_activation_observations()
            .is_ok_and(|games| {
                games.iter().any(|game| {
                    game.identity.game_id == id
                        && self.manager.games.validate_profile_activation(game).is_ok()
                })
            })
        {
            assert!(
                Instant::now() < deadline,
                "Game watcher did not confirm {id}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
fn request(manager: &GatewayManager, command: &str, mut fields: Value) -> Value {
    fields["command"] = json!(command);
    fields["clientId"] = json!("cockpit-automatic-test");
    manager.request(fields)
}
fn ok(manager: &GatewayManager, command: &str, fields: Value) -> Value {
    let reply = request(manager, command, fields);
    assert_eq!(reply["ok"], true, "{reply}");
    reply["state"]["profiles"].clone()
}
fn create(manager: &GatewayManager, name: &str) -> String {
    ok(manager, "profile_create", json!({"name":name}))["document"]["id"]
        .as_str()
        .unwrap()
        .into()
}
fn rule(manager: &GatewayManager, game: &str, id: &str, priority: i16) {
    let mut document = ok(manager, "profile_get", json!({"id":id}))["document"].clone();
    if document["eligibility"]["gameIds"] != json!([game]) {
        let revision = document["revision"].clone();
        document["eligibility"]["gameIds"] = json!([game]);
        ok(
            manager,
            "profile_save",
            json!({"document":document,"expectedRevision":revision}),
        );
    }
    ok(
        manager,
        "profile_game_rule_save",
        json!({"gameId":game,"profileId":id,"priority":priority,"enabled":true}),
    );
}
fn mode(manager: &GatewayManager, value: &str) {
    ok(manager, "profile_selection_mode", json!({"mode":value}));
}
fn owner(manager: &GatewayManager) -> Option<crate::profile_session::RunOwner> {
    manager
        .profile_session
        .lock()
        .unwrap()
        .status()
        .owner
        .clone()
}

#[test]
fn failed_peripheral_reconnects_back_off_per_run_owner_even_when_route_identity_flaps() {
    let run_owner = crate::profile_session::RunOwner {
        session: "11111111-1111-4111-8111-111111111111".into(),
        generation: 3,
        profile_id: osg_profiles::DEFAULT_PROFILE_ID.into(),
        profile_revision: 8,
        game_id: Some("dcs".into()),
    };
    let other_owner = crate::profile_session::RunOwner {
        generation: 4,
        ..run_owner.clone()
    };
    let now = Instant::now();
    let mut last = None;
    assert!(!peripheral_retry_blocked(last.as_ref(), &run_owner, now));

    record_peripheral_attempt(
        &mut last,
        run_owner.clone(),
        &Err("candidate changed".into()),
        now,
    );
    assert!(peripheral_retry_blocked(
        last.as_ref(),
        &run_owner,
        now + Duration::from_secs(4)
    ));
    // A new route/provider session fingerprint must not bypass the owner-level gate.
    assert!(peripheral_retry_blocked(
        last.as_ref(),
        &run_owner,
        now + Duration::from_secs(5) - Duration::from_millis(1)
    ));
    assert!(!peripheral_retry_blocked(
        last.as_ref(),
        &other_owner,
        now + Duration::from_secs(1)
    ));
    assert!(!peripheral_retry_blocked(
        last.as_ref(),
        &run_owner,
        now + Duration::from_secs(5)
    ));

    let retry = now + Duration::from_secs(5);
    record_peripheral_attempt(
        &mut last,
        run_owner.clone(),
        &Err("still offline".into()),
        retry,
    );
    assert!(peripheral_retry_blocked(
        last.as_ref(),
        &run_owner,
        retry + Duration::from_secs(9)
    ));
    assert!(!peripheral_retry_blocked(
        last.as_ref(),
        &run_owner,
        retry + Duration::from_secs(10)
    ));

    for attempt in 0..12 {
        let previous = last.as_ref().unwrap().at;
        let next = previous + peripheral_retry_delay(last.as_ref().unwrap().failures);
        record_peripheral_attempt(
            &mut last,
            run_owner.clone(),
            &Err(format!("route {attempt} changed")),
            next,
        );
    }
    assert_eq!(
        peripheral_retry_delay(last.as_ref().unwrap().failures),
        PERIPHERAL_RETRY_MAX
    );
    let recovered = last.as_ref().unwrap().at + PERIPHERAL_RETRY_MAX;
    record_peripheral_attempt(&mut last, run_owner.clone(), &Ok(()), recovered);
    assert_eq!(
        peripheral_retry_delay(last.as_ref().unwrap().failures),
        PERIPHERAL_RETRY_BASE
    );
}

#[test]
fn peripheral_reconnect_progress_is_created_only_after_preparation_and_at_handoff_admission() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    ok(
        manager,
        "profile_apply",
        json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}),
    );
    let run_owner = owner(manager).unwrap();
    let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
    let candidate = manager
        .profile_session
        .lock()
        .unwrap()
        .peripheral_candidate(&run_owner, epoch)
        .unwrap();
    let activation_id = std::cell::RefCell::new(None);

    let failed = crate::profile_session::apply_staged_admitted_checked(
        &manager.profile_session,
        candidate,
        |_| Err("Companion session changed during preparation.".into()),
        |_| -> Result<(), String> {
            panic!("failed read-only preparation must not announce activation progress");
        },
        |_| {},
        Some(&Some(run_owner.clone())),
    );
    assert!(failed.is_err());
    assert!(
        request(manager, "profile_activation_current", json!({}))["state"]["profileActivation"]
            .is_null()
    );

    let candidate = manager
        .profile_session
        .lock()
        .unwrap()
        .peripheral_candidate(&run_owner, epoch)
        .unwrap();
    let observed_during_handoff = std::cell::Cell::new(false);
    let applied = crate::profile_session::apply_staged_admitted_checked(
        &manager.profile_session,
        candidate,
        |candidate| manager.prepare_profile_at(candidate, epoch),
        |candidate| {
            let admission = manager.profile_admission.write().unwrap();
            let game = manager.game_admission.read().unwrap();
            let id = manager
                .start_peripheral_profile_reconnect(candidate)
                .unwrap();
            *activation_id.borrow_mut() = Some(id.clone());
            observed_during_handoff.set(
                request(manager, "profile_activation_current", json!({}))["state"]
                    ["profileActivation"]["activationId"]
                    == id,
            );
            Ok((admission, game))
        },
        |coordinator| manager.commit_profile_apply(coordinator, epoch),
        Some(&Some(run_owner)),
    );
    assert!(applied.is_ok());
    assert!(
        observed_during_handoff.get(),
        "successful reconnection exposes progress during the admitted handoff"
    );
    let id = activation_id.into_inner().unwrap();
    manager.finish_profile_activation(&id, &json!({"ok":true}));
    let completed = request(
        manager,
        "profile_activation_status",
        json!({"activationId":id}),
    );
    assert_eq!(
        completed["state"]["profileActivation"]["phase"],
        "succeeded"
    );
    assert_eq!(
        completed["state"]["profileActivation"]["origin"],
        "peripheral-reconnect"
    );
    manager.shutdown();
}

#[test]
fn manual_vehicle_switch_waits_for_confirmed_identity_before_reapplying() {
    let fixture = Fixture::with_vehicle_catalogues();
    let manager = &fixture.manager;
    let id = create(manager, "Vehicle variants");
    let mut document = ok(manager, "profile_get", json!({"id":id}))["document"].clone();
    document["eligibility"]["gameIds"] = json!(["dcs"]);
    document["vehicleTabs"] = json!([
        {"id":"hornet","gameId":"dcs","vehicleId":"FA-18C_hornet","vehicleName":"Hornet","nodeIds":["hornet-constant"]},
        {"id":"viper","gameId":"dcs","vehicleId":"F-16C_50","vehicleName":"Viper","nodeIds":["viper-constant"]}
    ]);
    document["processingNodes"] = json!([
        {"id":"base-constant","name":"Base","operation":{"kind":"constant","value":true},"inputs":[],"outputs":[{"id":"out","name":"out","direction":"output","contract":{"delivery":"state","schema":{"type":"boolean"},"freshnessMs":1000,"fallback":false}}]},
        {"id":"hornet-constant","name":"Hornet","operation":{"kind":"constant","value":true},"inputs":[],"outputs":[{"id":"out","name":"out","direction":"output","contract":{"delivery":"state","schema":{"type":"boolean"},"freshnessMs":1000,"fallback":false}}]},
        {"id":"viper-constant","name":"Viper","operation":{"kind":"constant","value":false},"inputs":[],"outputs":[{"id":"out","name":"out","direction":"output","contract":{"delivery":"state","schema":{"type":"boolean"},"freshnessMs":1000,"fallback":false}}]}
    ]);
    let revision = document["revision"].clone();
    let saved = ok(
        manager,
        "profile_save",
        json!({"document":document,"expectedRevision":revision}),
    );
    let revision = saved["document"]["revision"].clone();
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    manager.games.set_test_vehicle("dcs", Some("FA-18C_hornet"));
    ok(
        manager,
        "profile_apply",
        json!({"id":id,"expectedRevision":revision,"gameId":"dcs"}),
    );
    let hornet = owner(manager).unwrap();
    let active_nodes = |owner: &crate::profile_session::RunOwner| {
        let request = crate::profile_session::topology::Request::parse(
            &json!({"command":"profile_runtime_topology","owner":owner,"section":"nodes"}),
        )
        .unwrap();
        let page = serde_json::to_value(
            manager
                .profile_session
                .lock()
                .unwrap()
                .inspect_topology(&request)
                .unwrap(),
        )
        .unwrap();
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|node| node["id"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(active_nodes(&hornet), ["base-constant", "hornet-constant"]);
    assert_eq!(
        manager.profile_automatic.config().0.mode,
        SelectionMode::Manual
    );
    for _ in 0..3 {
        manager.poll_vehicle_profile();
        assert_eq!(owner(manager), Some(hornet.clone()));
    }
    // Saving without applying must not substitute a newer source into a
    // vehicle switch of the existing admitted run.
    let mut stored = ok(manager, "profile_get", json!({"id":id}))["document"].clone();
    let stored_revision = stored["revision"].clone();
    stored["name"] = json!("Unapplied saved edit");
    stored["vehicleTabs"].as_array_mut().unwrap().pop();
    ok(
        manager,
        "profile_save",
        json!({"document":stored,"expectedRevision":stored_revision}),
    );
    manager.games.set_test_vehicle("dcs", Some("F-16C_50"));
    manager.profile_session.lock().unwrap().poll().unwrap();
    manager.poll_vehicle_profile();
    let viper = owner(manager).expect("Vehicle change must install the matching profile variant");
    assert!(viper.generation > hornet.generation);
    assert_eq!(viper.profile_id, id);
    assert_eq!(viper.profile_revision, hornet.profile_revision);
    assert_eq!(active_nodes(&viper), ["base-constant", "viper-constant"]);
    let switched = request(manager, "profile_activation_current", json!({}))["state"]
        ["profileActivation"]
        .clone();
    assert_eq!(switched["origin"], "vehicle-switch");
    assert_eq!(switched["phase"], "succeeded");
    assert_eq!(switched["profileName"], "Vehicle variants");
    assert_eq!(switched["vehicleName"], "Viper");
    assert_eq!(switched["message"], "Viper settings applied.");
    assert_eq!(switched["canCancel"], false);
    assert!(switched["steps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|step| step["step"] == "switching-vehicle"));
    for _ in 0..3 {
        manager.poll_vehicle_profile();
        assert_eq!(owner(manager), Some(viper.clone()));
    }
    manager.games.set_test_vehicle("dcs", None);
    manager.profile_session.lock().unwrap().poll().unwrap();
    manager.poll_vehicle_profile();
    assert_eq!(
        owner(manager),
        Some(viper.clone()),
        "An unknown observation must retain the applied variant and owner"
    );
    assert_eq!(active_nodes(&viper), ["base-constant", "viper-constant"]);
    manager
        .games
        .set_test_vehicle("dcs", Some("unconfigured-aircraft"));
    manager.profile_session.lock().unwrap().poll().unwrap();
    manager.poll_vehicle_profile();
    let base = owner(manager).expect("A confirmed unconfigured vehicle selects Base");
    assert!(base.generation > viper.generation);
    assert_eq!(active_nodes(&base), ["base-constant"]);
    let base_progress = request(manager, "profile_activation_current", json!({}))["state"]
        ["profileActivation"]
        .clone();
    assert_eq!(base_progress["vehicleName"], "Base");
    assert_eq!(base_progress["phase"], "succeeded");
    assert_ne!(
        base_progress["activationId"], switched["activationId"],
        "Each automatic handoff needs a fresh operation identity"
    );
    manager
        .games
        .set_test_vehicle("dcs", Some("unconfigured-aircraft"));
    manager.poll_vehicle_profile();
    assert_eq!(owner(manager), Some(base.clone()));
    assert_eq!(
        manager.profile_automatic.config().0.mode,
        SelectionMode::Manual
    );
    ok(manager, "profile_stop", json!({}));
    manager.games.set_test_vehicle("dcs", Some("FA-18C_hornet"));
    manager.poll_vehicle_profile();
    assert!(owner(manager).is_none());
}

#[test]
fn vehicle_switch_failure_is_visible_and_retries_after_backoff_without_replaying_on_poll() {
    let mut fixture = Fixture::with_vehicle_catalogues();
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    let manager = &mut fixture.manager;
    let id = create(manager, "Retry vehicle settings");
    let mut document = ok(manager, "profile_get", json!({"id":id}))["document"].clone();
    let revision = document["revision"].clone();
    document["eligibility"]["gameIds"] = json!(["dcs"]);
    document["vehicleTabs"] = json!([{"id":"hornet","gameId":"dcs","vehicleId":"FA-18C_hornet","vehicleName":"Hornet","nodeIds":[]}]);
    let revision = ok(
        manager,
        "profile_save",
        json!({"document":document,"expectedRevision":revision}),
    )["document"]["revision"]
        .clone();
    manager.games.set_test_vehicle("dcs", None);
    ok(
        manager,
        "profile_apply",
        json!({"id":id,"expectedRevision":revision,"gameId":"dcs"}),
    );
    let base = owner(manager).unwrap();
    let prepare = manager.profile_prepare.clone();
    manager.profile_prepare =
        Arc::new(|_| Err("Injected temporary vehicle preparation failure".into()));
    manager.games.set_test_vehicle("dcs", Some("FA-18C_hornet"));
    manager.profile_session.lock().unwrap().poll().unwrap();
    manager.poll_vehicle_profile();
    assert_eq!(owner(manager), Some(base.clone()));
    assert!(manager
        .profile_session
        .lock()
        .unwrap()
        .status()
        .degradation
        .iter()
        .any(|message| message.contains("Injected temporary")));
    let failed = request(manager, "profile_activation_current", json!({}))["state"]
        ["profileActivation"]
        .clone();
    assert_eq!(failed["origin"], "vehicle-switch");
    assert_eq!(failed["phase"], "failed");
    assert_eq!(failed["outcome"], "previous-active");
    assert!(failed["error"]
        .as_str()
        .unwrap()
        .contains("Injected temporary"));
    manager.profile_prepare = prepare;
    manager.poll_vehicle_profile();
    assert_eq!(
        owner(manager),
        Some(base.clone()),
        "The immediate poll must honor retry backoff"
    );
    let attempted_at = manager
        .profile_automatic
        .state
        .lock()
        .unwrap()
        .last_vehicle_attempt
        .as_ref()
        .unwrap()
        .2;
    let just_before_retry = attempted_at + VEHICLE_RETRY_DELAY - Duration::from_millis(40);
    assert_eq!(
        manager.automatic_reconciliation_wait(attempted_at, attempted_at),
        Some(VEHICLE_RETRY_DELAY)
    );
    assert_eq!(
        manager.automatic_reconciliation_wait(just_before_retry, just_before_retry),
        Some(Duration::from_millis(40))
    );
    assert_eq!(
        manager
            .automatic_reconciliation_wait(just_before_retry, attempted_at + VEHICLE_RETRY_DELAY),
        Some(Duration::ZERO)
    );
    manager
        .profile_automatic
        .state
        .lock()
        .unwrap()
        .last_vehicle_attempt
        .as_mut()
        .unwrap()
        .2 = Instant::now() - Duration::from_secs(6);
    manager.games.set_test_vehicle("dcs", Some("FA-18C_hornet"));
    manager.poll_vehicle_profile();
    assert!(owner(manager).unwrap().generation > base.generation);
    let retried = request(manager, "profile_activation_current", json!({}))["state"]
        ["profileActivation"]
        .clone();
    assert_eq!(retried["phase"], "succeeded");
    assert_ne!(retried["activationId"], failed["activationId"]);
    ok(manager, "profile_stop", json!({}));
    let now = Instant::now();
    assert_eq!(manager.automatic_reconciliation_wait(now, now), None);
}

#[test]
fn vehicle_progress_is_visible_during_preparation_and_stop_fences_its_completion() {
    let mut fixture = Fixture::with_vehicle_catalogues();
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    let id = create(&fixture.manager, "Tracked aircraft");
    let mut document = ok(&fixture.manager, "profile_get", json!({"id":id}))["document"].clone();
    let revision = document["revision"].clone();
    document["eligibility"]["gameIds"] = json!(["dcs"]);
    document["vehicleTabs"] = json!([{"id":"hornet","gameId":"dcs","vehicleId":"FA-18C_hornet","vehicleName":"Hornet","nodeIds":[]}]);
    let revision = ok(
        &fixture.manager,
        "profile_save",
        json!({"document":document,"expectedRevision":revision}),
    )["document"]["revision"]
        .clone();
    fixture.manager.games.set_test_vehicle("dcs", None);
    ok(
        &fixture.manager,
        "profile_apply",
        json!({"id":id,"expectedRevision":revision,"gameId":"dcs"}),
    );
    fixture
        .manager
        .games
        .set_test_vehicle("dcs", Some("FA-18C_hornet"));
    fixture
        .manager
        .profile_session
        .lock()
        .unwrap()
        .poll()
        .unwrap();
    let (entered, observed) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let released = Mutex::new(released);
    let prepare = fixture.manager.profile_prepare.clone();
    fixture.manager.profile_prepare = Arc::new(move |candidate| {
        let staged = prepare(candidate)?;
        entered
            .send(())
            .map_err(|_| "Vehicle progress observer closed.".to_owned())?;
        released
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| "Vehicle preparation gate was not released.".to_owned())?;
        Ok(staged)
    });
    let manager = Arc::new(fixture.manager);
    let applying = manager.clone();
    let worker = std::thread::spawn(move || applying.poll_vehicle_profile());
    observed
        .recv_timeout(Duration::from_secs(5))
        .expect("Vehicle preparation did not enter its native gate");
    let progress = request(&manager, "profile_activation_current", json!({}))["state"]
        ["profileActivation"]
        .clone();
    assert_eq!(progress["origin"], "vehicle-switch");
    assert_eq!(progress["phase"], "preparing");
    assert_eq!(progress["profileName"], "Tracked aircraft");
    assert_eq!(progress["vehicleName"], "Hornet");
    assert_eq!(progress["canCancel"], false);
    let activation = progress["activationId"].as_str().unwrap();
    let epoch = manager.profile_admission_epoch.load(Ordering::Acquire);
    assert_eq!(
        request(
            &manager,
            "profile_activation_cancel",
            json!({"activationId":activation})
        )["ok"],
        false
    );
    assert_eq!(
        manager.profile_admission_epoch.load(Ordering::Acquire),
        epoch,
        "A notification cannot cancel automatic vehicle selection"
    );
    ok(&manager, "profile_stop", json!({}));
    release.send(()).unwrap();
    worker.join().unwrap();
    let completed = request(
        &manager,
        "profile_activation_status",
        json!({"activationId":activation}),
    )["state"]["profileActivation"]
        .clone();
    assert_eq!(completed["phase"], "failed");
    assert_eq!(completed["outcome"], "inactive");
    assert!(completed["error"]
        .as_str()
        .unwrap()
        .contains("newer native control"));
    assert!(owner(&manager).is_none());
    assert!(
        request(&manager, "profile_activation_current", json!({}))["state"]["profileActivation"]
            .is_null(),
        "The retired switch must not reopen after newer deactivation"
    );
    manager.shutdown();
}

#[test]
fn native_rules_are_strict_passive_and_stale_rules_can_be_removed_or_disabled() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let id = create(manager, "Hardware");
    for extra in ["executable", "pid", "processSession", "sample", "resume"] {
        let mut fields = json!({"gameId":"dcs","profileId":id,"priority":7,"enabled":true});
        fields[extra] = json!("forged");
        assert_eq!(
            request(manager, "profile_game_rule_save", fields)["ok"],
            false
        );
    }
    assert_eq!(
        request(
            manager,
            "profile_game_rule_save",
            json!({"gameId":"dcs","profileId":id,"priority":32768,"enabled":true})
        )["ok"],
        false
    );
    rule(manager, "dcs", &id, 7);
    assert!(owner(manager).is_none());
    assert_eq!(
        ok(manager, "profile_automatic_status", json!({}))["automatic"]["rules"][0]["identity"]
            ["executable"],
        executable("dcs")
    );
    fixture.games.invalid.store(true, Ordering::Release);
    assert_eq!(
        request(
            manager,
            "profile_game_rule_save",
            json!({"gameId":"dcs","profileId":id,"priority":7,"enabled":true})
        )["ok"],
        false
    );
    ok(
        manager,
        "profile_game_rule_save",
        json!({"gameId":"dcs","profileId":id,"priority":7,"enabled":false}),
    );
    ok(manager, "profile_game_rule_remove", json!({"gameId":"dcs"}));
    assert_eq!(
        request(manager, "profile_game_rule_remove", json!({"gameId":"dcs"}))["ok"],
        false
    );
    assert!(owner(manager).is_none());
}
#[test]
fn automatic_apply_is_idempotent_and_editor_save_preserves_game_and_automatic_policy() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let id = create(manager, "A");
    rule(manager, "dcs", &id, 0);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    manager.poll_automatic();
    assert!(owner(manager).is_none(), "Manual remains pinned");
    mode(manager, "automatic");
    manager.poll_automatic();
    let first = owner(manager).unwrap_or_else(|| panic!("{}", manager.profile_automatic.view()));
    assert_eq!(first.profile_id, id);
    assert_eq!(first.game_id.as_deref(), Some("dcs"));
    let now = Instant::now();
    assert_eq!(manager.automatic_reconciliation_wait(now, now), None);
    for _ in 0..4 {
        manager.poll_automatic();
    }
    assert_eq!(owner(manager), Some(first.clone()));
    assert_eq!(manager.profile_automatic.view()["status"], "active");
    ok(
        manager,
        "profile_rename",
        json!({"id":id,"expectedRevision":2,"name":"Edited saved profile"}),
    );
    manager.poll_automatic();
    assert_eq!(owner(manager), Some(first.clone()));
    let policy = manager.profile_automatic.config();
    let document = ok(manager, "profile_get", json!({"id":id}))["document"].clone();
    let saved = ok(
        manager,
        "profile_editor_save",
        json!({"document":document,"expectedRevision":3,"assignments":[]}),
    );
    assert_eq!(
        saved["saveApplication"],
        json!({"state":"applied","error":null})
    );
    let current = owner(manager).unwrap();
    assert_ne!(current, first);
    assert_eq!(current.profile_revision, 4);
    assert_eq!(current.game_id, first.game_id);
    assert_eq!(manager.profile_automatic.config(), policy);
    for _ in 0..4 {
        manager.poll_automatic();
    }
    assert_eq!(owner(manager), Some(current.clone()));
    fixture.games.processes.lock().unwrap().clear();
    let deadline = Instant::now() + Duration::from_secs(2);
    while !manager
        .games
        .profile_activation_observations()
        .unwrap()
        .is_empty()
    {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    manager.poll_automatic();
    let fallback = owner(manager).unwrap();
    assert_eq!(fallback.profile_id, osg_profiles::DEFAULT_PROFILE_ID);
    assert!(fallback.game_id.is_none());
    assert!(fallback.generation > current.generation);
    manager.poll_automatic();
    assert_eq!(owner(manager), Some(fallback));
    ok(manager, "profile_stop", json!({}));
    assert!(owner(manager).is_none());
    manager.poll_automatic();
    assert!(owner(manager).is_none(), "Stop must not reacquire Default");
    assert_eq!(manager.profile_automatic.view()["mode"], "manual");
}
#[test]
fn ties_manual_pin_emergency_stop_and_explicit_automatic_resume_are_authoritative() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let a = create(manager, "A");
    let b = create(manager, "B");
    rule(manager, "dcs", &a, 1);
    rule(manager, "x-plane-12", &b, 1);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(manager, "automatic");
    manager.poll_automatic();
    let first = owner(manager).unwrap();
    fixture.process("x-plane-12", 1);
    fixture.wait_game("x-plane-12");
    manager.poll_automatic();
    assert_eq!(owner(manager), Some(first));
    assert_eq!(manager.profile_automatic.view()["status"], "conflict");
    rule(manager, "x-plane-12", &b, 2);
    manager.poll_automatic();
    assert_eq!(owner(manager).unwrap().profile_id, b);
    mode(manager, "manual");
    assert_eq!(manager.profile_automatic.view()["manualProfileId"], b);
    manager.poll_automatic();
    assert_eq!(owner(manager).unwrap().profile_id, b);
    ok(
        manager,
        "profile_apply",
        json!({"id":a,"expectedRevision":2}),
    );
    let manual = owner(manager).unwrap();
    fixture.process("dcs", 2);
    manager.poll_automatic();
    assert_eq!(owner(manager), Some(manual));
    mode(manager, "automatic");
    manager.poll_automatic();
    assert_eq!(owner(manager).unwrap().profile_id, b);
    ok(manager, "profile_stop", json!({}));
    fixture.process("x-plane-12", 2);
    manager.poll_automatic();
    assert!(owner(manager).is_none());
    assert_eq!(manager.profile_automatic.view()["mode"], "manual");
    mode(manager, "automatic");
    fixture.wait_game("x-plane-12");
    manager.poll_automatic();
    assert!(owner(manager).is_some());
}
#[test]
fn delayed_automatic_stage_is_cancelled_by_stop_and_pending_apply_blocks_learning() {
    let mut fixture = Fixture::new();
    let id = create(&fixture.manager, "A");
    rule(&fixture.manager, "dcs", &id, 0);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(&fixture.manager, "automatic");
    let barrier = Arc::new(Barrier::new(2));
    let gate = barrier.clone();
    let prepare = fixture.manager.profile_prepare.clone();
    fixture.manager.profile_prepare = Arc::new(move |candidate| {
        let staged = prepare(candidate)?;
        gate.wait();
        gate.wait();
        Ok(staged)
    });
    let manager = Arc::new(fixture.manager);
    let applying = manager.clone();
    let worker = std::thread::spawn(move || applying.poll_automatic());
    barrier.wait();
    let denied = request(
        &manager,
        "profile_input_learn_start",
        json!({"resourceId":"untrusted","generation":"0","capabilityRevision":"bad"}),
    );
    assert_eq!(denied["ok"], false);
    assert!(denied["error"]
        .as_str()
        .unwrap()
        .contains("pending profile activation"));
    ok(&manager, "profile_stop", json!({}));
    barrier.wait();
    worker.join().unwrap();
    assert!(owner(&manager).is_none());
    assert_eq!(manager.profile_automatic.view()["mode"], "manual");
    manager.shutdown();
}

#[test]
fn external_game_activation_has_tracked_progress_and_exact_cancel_without_launching_a_game() {
    let mut fixture = Fixture::new();
    ok(
        &fixture.manager,
        "profile_apply",
        json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}),
    );
    let previous = owner(&fixture.manager);
    let id = create(&fixture.manager, "Automatic flight");
    rule(&fixture.manager, "dcs", &id, 0);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(&fixture.manager, "automatic");
    let (entered, observed) = std::sync::mpsc::channel();
    let (release, released) = std::sync::mpsc::channel();
    let released = Mutex::new(released);
    let prepare = fixture.manager.profile_prepare.clone();
    fixture.manager.profile_prepare = Arc::new(move |candidate| {
        let staged = prepare(candidate)?;
        entered
            .send(())
            .map_err(|_| "The progress observer closed.".to_owned())?;
        released
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .map_err(|_| {
                "The automatic progress test did not release its native gate.".to_owned()
            })?;
        Ok(staged)
    });
    let manager = Arc::new(fixture.manager);
    let applying = manager.clone();
    let worker = std::thread::spawn(move || applying.poll_automatic());
    observed
        .recv_timeout(Duration::from_secs(5))
        .expect("Automatic preparation did not enter its native gate");
    let current = request(&manager, "profile_activation_current", json!({}));
    let progress = current["state"]["profileActivation"].clone();
    let activation_id = progress["activationId"].as_str().unwrap().to_owned();
    let cancelled = request(
        &manager,
        "profile_activation_cancel",
        json!({"activationId":activation_id}),
    );
    release.send(()).unwrap();
    worker.join().unwrap();
    assert_eq!(current["ok"], true, "{current}");
    assert_eq!(progress["origin"], "automatic");
    assert_eq!(progress["profileId"], id);
    assert_eq!(progress["profileName"], "Automatic flight");
    assert_eq!(progress["phase"], "preparing");
    assert_eq!(cancelled["ok"], true, "{cancelled}");
    let response = request(
        &manager,
        "profile_activation_status",
        json!({"activationId":activation_id}),
    );
    let completed = &response["state"]["profileActivation"];
    assert_eq!(response["ok"], true, "{response}");
    assert_eq!(completed["phase"], "cancelled", "{completed}");
    assert_eq!(completed["outcome"], "previous-active");
    assert!(!completed["steps"]
        .as_array()
        .unwrap()
        .iter()
        .any(|step| step["step"] == "launching"));
    assert_eq!(owner(&manager), previous);
    manager.poll_automatic();
    assert_eq!(
        owner(&manager),
        previous,
        "Process polling must not replay a cancelled activation"
    );
    manager.shutdown();
}
#[test]
fn final_admission_reverifies_process_even_before_cached_observer_catches_replacement() {
    let mut fixture = Fixture::new();
    let id = create(&fixture.manager, "A");
    rule(&fixture.manager, "dcs", &id, 0);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(&fixture.manager, "automatic");
    let barrier = Arc::new(Barrier::new(2));
    let gate = barrier.clone();
    let prepare = fixture.manager.profile_prepare.clone();
    fixture.manager.profile_prepare = Arc::new(move |candidate| {
        let staged = prepare(candidate)?;
        gate.wait();
        gate.wait();
        Ok(staged)
    });
    let manager = Arc::new(fixture.manager);
    let applying = manager.clone();
    let worker = std::thread::spawn(move || applying.poll_automatic());
    barrier.wait();
    fixture.games.processes.lock().unwrap().insert(
        "dcs".into(),
        ProcessIdentity {
            pid: 42,
            path: executable("dcs"),
            epoch: 2,
        },
    );
    barrier.wait();
    worker.join().unwrap();
    assert!(owner(&manager).is_none());
    assert_eq!(manager.profile_automatic.view()["status"], "failed");
    manager.shutdown();
}
#[test]
fn startup_recovery_blocks_automatic_activation_without_replaying_then_explicit_recovery_reconciles(
) {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let id = create(manager, "A");
    rule(manager, "dcs", &id, 0);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(manager, "automatic");
    manager.poll_automatic();
    assert!(owner(manager).is_some());
    let journal = fixture.directory.path().join("session.json");
    let bytes = osg_persistence::test_support::read_evidence(&journal, "recovery-profile").unwrap();
    manager.profile_session.lock().unwrap().stop().unwrap();
    osg_persistence::test_support::write_evidence(&journal, "recovery-profile", Some(&bytes))
        .unwrap();
    let host = || {
        crate::profile_session_host::NativeProfileHost::new(
            manager.profile_resources.clone(),
            manager.controllers.clone(),
            manager.games.clone(),
            manager.companion_host.clone(),
            manager.profile_panels.clone(),
            false,
            manager.profile_admission_epoch.clone(),
        )
    };
    let empty = crate::profile_session::Coordinator::new(host(), None);
    let previous = std::mem::replace(&mut *manager.profile_session.lock().unwrap(), empty);
    drop(previous);
    let recovered = crate::profile_session::Coordinator::new(host(), Some(journal));
    assert_eq!(
        recovered.status().state,
        crate::profile_session::State::RecoveryNeeded
    );
    *manager.profile_session.lock().unwrap() = recovered;
    manager.poll_automatic();
    assert!(owner(manager).is_none());
    assert_eq!(manager.profile_automatic.view()["status"], "blocked");
    ok(manager, "profile_recover", json!({}));
    manager.poll_automatic();
    assert!(owner(manager).is_some());
}
#[test]
fn stop_latch_does_not_wait_for_the_policy_mutex_and_background_worker_owns_no_manager_cycle() {
    let runtime = Arc::new(Runtime::new(None));
    let locked = runtime.state.lock().unwrap();
    let cloned = runtime.clone();
    let worker = std::thread::spawn(move || cloned.control("profile_stop"));
    worker.join().unwrap();
    assert!(runtime.emergency.load(Ordering::Acquire));
    drop(locked);
    let fixture = Fixture::new();
    let manager = Arc::new(fixture.manager);
    let weak = Arc::downgrade(&manager);
    manager.start_automatic();
    manager.shutdown();
    drop(manager);
    assert!(weak.upgrade().is_none());
}

#[test]
fn pending_operator_policy_cannot_be_overtaken_by_a_prepared_automatic_run() {
    let mut fixture = Fixture::new();
    let id = create(&fixture.manager, "A");
    rule(&fixture.manager, "dcs", &id, 0);
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(&fixture.manager, "automatic");
    let barrier = Arc::new(Barrier::new(2));
    let gate = barrier.clone();
    let prepare = fixture.manager.profile_prepare.clone();
    fixture.manager.profile_prepare = Arc::new(move |candidate| {
        let staged = prepare(candidate)?;
        gate.wait();
        gate.wait();
        Ok(staged)
    });
    let manager = Arc::new(fixture.manager);
    let applying = manager.clone();
    let worker = std::thread::spawn(move || applying.poll_automatic());
    barrier.wait();
    let pending = manager
        .profile_automatic
        .begin_control("profile_selection_mode")
        .unwrap();
    barrier.wait();
    worker.join().unwrap();
    assert!(owner(&manager).is_none());
    assert_eq!(manager.profile_automatic.view()["status"], "failed");
    drop(pending);
    manager.shutdown();
}
#[test]
fn actual_background_worker_selects_default_after_external_game_exit() {
    let fixture = Fixture::new();
    let id = create(&fixture.manager, "A");
    rule(&fixture.manager, "dcs", &id, 0);
    mode(&fixture.manager, "automatic");
    let manager = Arc::new(fixture.manager);
    manager.start_automatic();
    fixture.games.processes.lock().unwrap().insert(
        "dcs".into(),
        ProcessIdentity {
            pid: 42,
            path: executable("dcs"),
            epoch: 1,
        },
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !owner(&manager).is_some_and(|owner| owner.profile_id == id) {
        assert!(
            Instant::now() < deadline,
            "Background apply failed: {}",
            manager.profile_automatic.view()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let applied = owner(&manager).unwrap();
    std::thread::sleep(Duration::from_millis(550));
    assert_eq!(owner(&manager), Some(applied.clone()));
    fixture.games.processes.lock().unwrap().clear();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !owner(&manager).is_some_and(|owner| {
        owner.profile_id == osg_profiles::DEFAULT_PROFILE_ID && owner.game_id.is_none()
    }) {
        assert!(
            Instant::now() < deadline,
            "Default fallback did not activate"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let fallback = owner(&manager).unwrap();
    assert!(fallback.generation > applied.generation);
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(owner(&manager), Some(fallback));
    ok(&manager, "profile_stop", json!({}));
    assert!(owner(&manager).is_none());
    std::thread::sleep(Duration::from_millis(700));
    assert!(
        owner(&manager).is_none(),
        "A stale game event must not undo Stop"
    );
    assert_eq!(manager.profile_automatic.view()["mode"], "manual");
    manager.shutdown();
}

#[test]
fn malformed_optional_automation_storage_blocks_automatic_but_preserves_explicit_manual_use() {
    let mut fixture = Fixture::new();
    let path = fixture.directory.path().join("automatic.json");
    std::fs::write(&path, b"{").unwrap();
    crate::persistence::test_support::record(&path, "profiles", "selection", b"{");
    fixture.manager.profile_automatic = Runtime::new(Some(path.clone()));
    let id = create(&fixture.manager, "Manual hardware");
    ok(
        &fixture.manager,
        "profile_apply",
        json!({"id":id,"expectedRevision":1}),
    );
    assert_eq!(owner(&fixture.manager).unwrap().profile_id, id);
    assert_eq!(std::fs::read(&path).unwrap(), b"{");
    assert_eq!(
        request(
            &fixture.manager,
            "profile_selection_mode",
            json!({"mode":"automatic"})
        )["ok"],
        false
    );
    fixture.manager.poll_automatic();
    assert_eq!(owner(&fixture.manager).unwrap().profile_id, id);
    ok(&fixture.manager, "profile_stop", json!({}));
    assert!(owner(&fixture.manager).is_none());
    assert_eq!(std::fs::read(path).unwrap(), b"{");
}

#[test]
fn external_activation_reports_enumeration_restart_only_for_successful_game_context_changes() {
    let runtime = Runtime::new(None);
    let mut target = Target::default();
    target.game_id = Some("dcs".into());
    target.process_session = Some("native-proof".into());
    runtime.finish(0, target.clone(), &Ok(()), true);
    assert!(runtime.view()["message"]
        .as_str()
        .unwrap()
        .contains("may need a restart"));
    runtime.finish(0, target.clone(), &Ok(()), false);
    assert!(!runtime.view()["message"]
        .as_str()
        .unwrap()
        .contains("restart"));
    runtime.finish(0, Target::default(), &Ok(()), true);
    assert!(!runtime.view()["message"]
        .as_str()
        .unwrap()
        .contains("restart"));
    runtime.finish(0, target, &Err("native preparation rejected".into()), true);
    assert_eq!(runtime.view()["message"], "native preparation rejected");
}

#[test]
fn failed_manual_pin_storage_inhibits_automatic_events_after_explicit_selection() {
    let mut fixture = Fixture::new();
    let path = fixture.directory.path().join("automatic.json");
    fixture.manager.profile_automatic = Runtime::new(Some(path.clone()));
    mode(&fixture.manager, "automatic");
    let id = create(&fixture.manager, "Manual choice");
    let database = osg_persistence::Database::for_namespace(&path).unwrap();
    let _blocked = osg_persistence::test_support::hold_writer(&database).unwrap();
    assert_eq!(
        request(
            &fixture.manager,
            "profile_select",
            json!({"id":id,"selectionSource":"manual"})
        )["ok"],
        false
    );
    fixture.manager.poll_automatic();
    assert!(owner(&fixture.manager).is_none());
    assert!(fixture
        .manager
        .profile_automatic
        .emergency
        .load(Ordering::Acquire));
    assert_eq!(
        fixture.manager.profile_automatic.view()["status"],
        "blocked"
    );
}

#[test]
fn retired_pause_json_cannot_change_the_current_sql_selection_policy() {
    let mut fixture = Fixture::with_legacy_stop(true);
    let path = fixture.directory.path().join("automatic.json");
    fixture.manager.profile_automatic = Runtime::new(Some(path));
    mode(&fixture.manager, "automatic");
    fixture.manager.restore_automatic_selection();
    assert_eq!(
        fixture.manager.profile_automatic.view()["mode"],
        "automatic"
    );
    let retired: Value = serde_json::from_slice(
        &std::fs::read(fixture.directory.path().join("session.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(retired["paused"], true);
}

#[test]
fn desktop_stop_persists_manual_even_when_owned_cleanup_fails() {
    let mut fixture = Fixture::new();
    let path = fixture.directory.path().join("automatic.json");
    fixture.manager.profile_automatic = Runtime::new(Some(path.clone()));
    ok(
        &fixture.manager,
        "profile_apply",
        json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}),
    );
    mode(&fixture.manager, "automatic");
    fixture
        .manager
        .profile_session
        .lock()
        .unwrap()
        .fail_journal_saves(true);
    assert_eq!(
        request(&fixture.manager, "profile_desktop_stop", json!({}))["ok"],
        false
    );
    assert!(owner(&fixture.manager).is_none());
    assert_eq!(fixture.manager.profile_automatic.view()["mode"], "manual");
    assert_eq!(
        Store::new(Some(path)).load().unwrap().unwrap().mode,
        SelectionMode::Manual
    );
    fixture
        .manager
        .profile_session
        .lock()
        .unwrap()
        .fail_journal_saves(false);
    ok(&fixture.manager, "profile_recover", json!({}));
    fixture.manager.poll_automatic();
    assert!(owner(&fixture.manager).is_none());
}
#[test]
fn saved_context_alone_is_a_candidate_and_ambiguity_waits_for_a_remembered_choice() {
    let fixture = Fixture::new();
    let manager = &fixture.manager;
    let a = create(manager, "DCS A");
    let b = create(manager, "DCS B");
    for id in [&a, &b] {
        let mut document = ok(manager, "profile_get", json!({"id":id}))["document"].clone();
        document["eligibility"]["gameIds"] = json!(["dcs"]);
        ok(
            manager,
            "profile_save",
            json!({"document":document,"expectedRevision":1}),
        );
    }
    assert!(manager.profile_automatic.config().0.rules.is_empty());
    fixture.process("dcs", 1);
    fixture.wait_game("dcs");
    mode(manager, "automatic");
    manager.poll_automatic();
    assert!(owner(manager).is_none());
    assert!(manager.profile_automatic.view()["message"]
        .as_str()
        .unwrap()
        .contains("Several profiles"));
    ok(
        manager,
        "profile_game_preference_save",
        json!({"gameId":"dcs","profileId":b}),
    );
    manager.poll_automatic();
    let selected = owner(manager).unwrap();
    assert_eq!(selected.profile_id, b);
    ok(
        manager,
        "profile_game_preference_remove",
        json!({"gameId":"dcs"}),
    );
    manager.poll_automatic();
    assert_eq!(owner(manager), Some(selected));
}

#[path = "profile_automatic_candidate_tests.rs"]
mod candidate_tests;
