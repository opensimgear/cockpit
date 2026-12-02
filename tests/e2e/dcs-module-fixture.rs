//! Composed software protocol fixture: real DCS reader/profile/lease/serial/C
//! firmware, explicit fake game identity and UDP values. No actual game or board.
use super::*;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
#[path = "dcs-module-support.rs"]
mod support;
use support::*;

#[test]
#[ignore = "Requires built production C simulation manifest; run tests/e2e/run_dcs_module.py"]
fn dcs_altitude_drives_production_c_module_setter_and_withdraws_on_frozen_exports() {
    let manifest: Value = serde_json::from_slice(
        &std::fs::read(
            std::env::var_os("OSG_DCS_MODULE_E2E_MANIFEST").expect("Isolated firmware manifest"),
        )
        .unwrap(),
    )
    .unwrap();
    let root = PathBuf::from(manifest["artifacts"].as_str().unwrap());
    std::fs::create_dir_all(&root).unwrap();
    let uid = "1234567890abcdef12345678";
    let gateway_id = format!("stm32:{uid}");
    let module = "1234567890abcdef1234567890abcdef";
    let gateway = Process::spawn(
        manifest["gatewayBinary"].as_str().unwrap(),
        &[
            "--identity".into(),
            uid.into(),
            "--state-dir".into(),
            root.join("gateway").to_string_lossy().into(),
        ],
        &root.join("gateway.log"),
    );
    let manager = GatewayManager::with_options_at(
        Arc::new(NativeProvider),
        false,
        Some(root.join("anchor.json")),
    );
    let ports = wait(
        || request(&manager, "ports", json!({})),
        |v| {
            v["ports"]
                .as_array()
                .is_some_and(|p| p.iter().any(|p| p["serialNumber"] == uid))
        },
        "C gateway discovery",
    );
    let port = ports["ports"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["serialNumber"] == uid)
        .unwrap()["path"]
        .clone();
    request(
        &manager,
        "connect",
        json!({"gatewayId":gateway_id,"port":port}),
    );
    let repository = Path::new(manifest["deviceRepository"].as_str().unwrap());
    let mut config: Value = serde_json::from_slice(
        &std::fs::read(repository.join("simulation/configs/output-only.json")).unwrap(),
    )
    .unwrap();
    config["identity"] = json!(module);
    std::fs::write(
        root.join("output.json"),
        serde_json::to_vec(&config).unwrap(),
    )
    .unwrap();
    let mut device = Process::spawn(
        manifest["python"].as_str().unwrap(),
        &[
            repository
                .join("simulation/run.py")
                .to_string_lossy()
                .into(),
            "--config".into(),
            root.join("output.json").to_string_lossy().into(),
            "--gateway".into(),
            uid.into(),
            "--state-dir".into(),
            root.join("device").to_string_lossy().into(),
            "--output-dir".into(),
            manifest["deviceBuild"].as_str().unwrap().into(),
            "--no-build".into(),
        ],
        &root.join("device.log"),
    );
    wait(
        || request(&manager, "status", json!({"gatewayId":gateway_id})),
        |s| {
            s["modules"].as_array().is_some_and(|rows| {
                rows.iter()
                    .any(|r| r["id"] == module && r["online"] == true)
            }) && s["layoutPending"] == false
        },
        "C output module enrollment",
    );
    let before = device.admin("inspect");
    request(
        &manager,
        "action_describe",
        json!({"gatewayId":gateway_id,"moduleId":module}),
    );
    let baseline = device.admin("direct_action state");
    assert!(
        baseline["actions"]["states"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["id"] == "led.boolean.set_enabled" && row["values"][0] == false),
        "Capture the actual production-C startup fallback; no manual output write"
    );
    let udp_port = 5010;
    let listener = std::net::UdpSocket::bind(("127.0.0.1", udp_port))
        .expect("The isolated fixture requires the production-default DCS UDP port");
    drop(listener);
    let games = game(&root, udp_port);
    let wire = Wire::new(udp_port);
    let states = manager.sessions.clone();
    let io = manager.sessions.clone();
    let (collect, _, _, _) = crate::profile_resource_sources::collector(
        manager.controllers.clone(),
        Arc::new(osg_mapping_host::companions::CompanionProvider::new(
            Arc::new(|| 0),
        )),
        manager.companion_host.clone(),
        games.clone(),
        Arc::new(move || {
            states
                .lock()
                .unwrap()
                .iter()
                .map(|(id, adapter)| (id.clone(), adapter.cached_state()))
                .collect()
        }),
        Arc::new(move |request| {
            let adapter = io
                .lock()
                .unwrap()
                .get(request["gatewayId"].as_str().unwrap())
                .cloned()
                .unwrap();
            adapter.request(request)
        }),
        manager.module_usb.clone(),
        false,
    );
    let resources = Arc::new(crate::profile_resources::Runtime::new(None, collect, true));
    wait(
        || {
            resources.refresh_native().unwrap();
            resources
                .request(&json!({"command":"profile_resources_list"}))
                .unwrap()
        },
        |v| {
            v["resources"].as_array().is_some_and(|rows| {
                rows.iter().any(|r| {
                    r["attributes"]["gameId"] == "dcs"
                        && r["attributes"]["aircraftModule"] == "CommonData"
                })
            })
        },
        "DCS catalogue",
    );
    wait(
        || {
            resources.refresh_native().unwrap();
            let inventory = resources
                .request(&json!({"command":"profile_resources_list"}))
                .unwrap();
            let device = inventory["resources"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["attributes"]["moduleId"] == module)
                .unwrap();
            resources.request(&json!({"command":"profile_resources_inspect","resourceId":device["id"],"offset":0,"limit":128})).unwrap()
        },
        |details| {
            details["ports"].as_array().unwrap().iter().any(|port| {
                port["descriptor"]["id"] == "action:led.boolean.set_enabled"
                    && port["current"] == true
            })
        },
        "Current native LED action catalogue",
    );
    let candidate = build_candidate(
        &resources,
        &games,
        &manager.companion_host,
        manager.controllers.clone(),
        module,
    );
    std::fs::write(
        root.join("authored-profile.json"),
        serde_json::to_vec_pretty(&candidate.document).unwrap(),
    )
    .unwrap();
    let activation_started = Instant::now();
    let host = crate::profile_session_host::NativeProfileHost::new(
        resources.clone(),
        manager.controllers.clone(),
        games.clone(),
        manager.companion_host.clone(),
        manager.profile_panels.clone(),
        false,
        Arc::new(AtomicU64::new(1)),
    )
    .with_progress(Arc::new(move |_, step, message| {
        eprintln!(
            "fixture activation {}ms {step}: {message}",
            activation_started.elapsed().as_millis()
        );
    }));
    let mut coordinator =
        crate::profile_session::Coordinator::new(host, Some(root.join("profile-session.json")));
    let applied = coordinator.apply(candidate);
    std::fs::write(
        root.join("activation-status.json"),
        serde_json::to_vec_pretty(coordinator.status()).unwrap(),
    )
    .unwrap();
    applied.unwrap();
    let owner = coordinator.status().owner.clone().unwrap();
    let mut stages = Vec::new();
    for (name, altitude, frozen, expected) in [
        ("low", 9000, false, false),
        ("high", 10000, false, true),
        ("hysteresis", 9700, false, true),
        ("below-release", 9500, false, false),
        ("high-before-loss", 10000, false, true),
        ("frozen-export", 10000, true, false),
        ("fresh-source-without-reclaim", 10000, false, false),
    ] {
        wire.altitude.store(altitude, Ordering::Release);
        wire.frozen.store(frozen, Ordering::Release);
        let state = wait(
            || {
                coordinator.poll().unwrap();
                let request = crate::profile_session::inspection::Request::parse(&json!({
                    "command":"profile_runtime_inspect", "owner":owner,
                    "nodeId":"altitude-quantity"
                }))
                .unwrap();
                json!({"firmware":device.admin("direct_action state"),
                       "samples":coordinator.inspect(&request).unwrap()})
            },
            |v| {
                let source = v["samples"]["ports"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["endpoint"]["portId"] == "raw")
                    .unwrap();
                let source_matches = if frozen {
                    source["sample"]["status"] != "known"
                } else {
                    source["sample"]["status"] == "known"
                        && source["sample"]["value"]["value"].as_f64() == Some(altitude as f64)
                };
                source_matches
                    && v["firmware"]["actions"]["states"]
                        .as_array()
                        .is_some_and(|rows| {
                            rows.iter().any(|r| {
                                r["id"] == "led.boolean.set_enabled" && r["values"][0] == expected
                            })
                        })
            },
            name,
        );
        assert_eq!(
            coordinator.status().owner.as_ref(),
            Some(&owner),
            "Source freshness must not replace the owned run"
        );
        let request = crate::profile_session::inspection::Request::parse(&json!({
            "command":"profile_runtime_inspect", "owner":owner, "nodeId":"altitude-quantity"
        }))
        .unwrap();
        let inspected = serde_json::to_value(coordinator.inspect(&request).unwrap()).unwrap();
        stages.push(json!({
            "stage":name, "rawAltitudeFixtureFt":altitude, "frozenExportCounter":frozen,
            "firmwareReadback":state, "nativeSamples":inspected, "owner":owner
        }));
    }
    let no_reclaim_until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < no_reclaim_until {
        coordinator.poll().unwrap();
        let state = device.admin("direct_action state");
        assert!(
            state["actions"]["states"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| { r["id"] == "led.boolean.set_enabled" && r["values"][0] == false }),
            "Fresh telemetry must not reclaim a revoked physical lease: {state}"
        );
        std::thread::sleep(Duration::from_millis(25));
    }
    let revoked_status = serde_json::to_value(coordinator.status()).unwrap();
    assert!(
        revoked_status.to_string().contains("revoked"),
        "{revoked_status}"
    );
    coordinator.stop().unwrap();
    // Fresh telemetry cannot reclaim a revoked physical lease. Explicit Apply
    // captures a new lease; a real low-to-high transition then drives it.
    wire.altitude.store(9000, Ordering::Release);
    let candidate = build_candidate(
        &resources,
        &games,
        &manager.companion_host,
        manager.controllers.clone(),
        module,
    );
    coordinator.apply(candidate).unwrap();
    let reapplied_owner = coordinator.status().owner.clone().unwrap();
    assert_ne!(reapplied_owner, owner);
    for (altitude, expected) in [(9000, false), (10000, true)] {
        wire.altitude.store(altitude, Ordering::Release);
        wait(
            || {
                coordinator.poll().unwrap();
                device.admin("direct_action state")
            },
            |v| {
                v["actions"]["states"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|r| r["id"] == "led.boolean.set_enabled" && r["values"][0] == expected)
            },
            "Explicit Apply restores physical delivery",
        );
    }
    coordinator.stop().unwrap();
    wait(
        || device.admin("direct_action state"),
        |v| {
            v["actions"]["states"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["id"] == "led.boolean.set_enabled" && r["values"][0] == false)
        },
        "Stop captured fallback",
    );
    let after = device.admin("inspect");
    for field in [
        "settingsErases",
        "settingsPrograms",
        "moduleReconnects",
        "descriptorHex",
    ] {
        assert_eq!(after[field], before[field], "{field}");
    }
    assert_eq!(after["module"]["config"], before["module"]["config"]);
    let evidence = json!({
        "protocolFixture":true, "actualGame":false, "hardware":false,
        "productionCReadback":true,
        "source":"CommonData ALT_MSL_FT, explicit fixture process and official-format advancing UDP exports",
        "route":"raw ft -> declare quantity -> metres -> hysteresis -> explicit setter -> actual production C boolean LED",
        "stages":stages, "revokedLeaseStatus":revoked_status,
        "freshApplyOwner":reapplied_owner, "freshApplyRestoredDelivery":true,
        "stopRestoredFallback":true, "persistentConfigurationUnchanged":true
    });
    std::fs::write(
        root.join("evidence.json"),
        serde_json::to_vec_pretty(&evidence).unwrap(),
    )
    .unwrap();
    games.shutdown();
    manager.shutdown();
    drop(device);
    drop(gateway);
}
