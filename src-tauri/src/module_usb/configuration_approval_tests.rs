use super::*;
use std::sync::atomic::AtomicUsize;

fn prepare(
    service: &ModuleUsbService,
    route: &UsbRouteToken,
    reset: bool,
) -> UsbConfigurationApproval {
    service
        .prepare_configuration_approval("physical-endpoint", route.clone(), "editor-a", reset)
        .unwrap()
}
fn destructive_writes(device: &Arc<Mutex<Device>>) -> usize {
    device
        .lock()
        .unwrap()
        .writes
        .iter()
        .filter(|command| {
            command.starts_with("config reset ") || command.starts_with("config discard ")
        })
        .count()
}
fn reject_without_write(
    service: &ModuleUsbService,
    device: &Arc<Mutex<Device>>,
    plan: &UsbConfigurationApproval,
) {
    let before = destructive_writes(device);
    let called = Arc::new(AtomicUsize::new(0));
    let calls = called.clone();
    let error = service
        .apply_configuration_approval(
            plan,
            Arc::new(move || {
                calls.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        )
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert_eq!(called.load(Ordering::SeqCst), 0);
    assert_eq!(destructive_writes(device), before);
}

#[test]
fn configuration_approval_exact_state_and_receipts_match_trusted_path() {
    for reset in [false, true] {
        let (service, device) = setup();
        let route = connect(&service).route.unwrap();
        claim(&service, &route);
        let plan = prepare(&service, &route, reset);
        assert_eq!(plan.key(), "physical-endpoint");
        assert_eq!(plan.route(), &route);
        assert_eq!(plan.requester(), "editor-a");
        assert_eq!(plan.reset(), reset);
        let admitted = Arc::new(AtomicUsize::new(0));
        let called = admitted.clone();
        let receipt = service
            .apply_configuration_approval(
                &plan,
                Arc::new(move || {
                    called.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }),
            )
            .unwrap();
        assert_eq!(admitted.load(Ordering::SeqCst), 1);
        assert_eq!(destructive_writes(&device), 1);
        let (trusted, _) = setup();
        let trusted_route = connect(&trusted).route.unwrap();
        claim(&trusted, &trusted_route);
        let expected = trusted
            .request(UsbRequest::ConfigChange {
                route: trusted_route,
                client_id: "editor-a".into(),
                change: if reset {
                    ConfigChange::Reset
                } else {
                    ConfigChange::Discard
                },
            })
            .unwrap();
        assert_eq!(receipt.config, expected.config);
        assert_eq!(receipt.draft, expected.draft);
        assert_eq!(receipt.claimed_by, expected.claimed_by);
        // A successful command changes the source revision, making clones stale.
        reject_without_write(&service, &device, &plan.clone());
        service.shutdown();
        trusted.shutdown();
    }
}

#[test]
fn configuration_approval_rejects_exact_draft_and_active_replacements() {
    for draft in [false, true] {
        let (service, device) = setup();
        let route = connect(&service).route.unwrap();
        claim(&service, &route);
        let plan = prepare(&service, &route, false);
        // Exercise full-value comparison even if an untrusted source failed to
        // increase the revision or dirty bit for a changed valid definition.
        {
            let mut device = device.lock().unwrap();
            if draft {
                device.draft["name"] = json!("replacement");
            } else {
                device.active["name"] = json!("replacement");
            }
        }
        reject_without_write(&service, &device, &plan);
        service.shutdown();
    }
}

#[test]
fn configuration_approval_rejects_expiry_route_change_and_same_client_reclaim() {
    for change in 0..4 {
        let (service, device) = setup();
        let route = connect(&service).route.unwrap();
        claim(&service, &route);
        let plan = prepare(&service, &route, true);
        match change {
            0 => {
                let mut d = device.lock().unwrap();
                d.owner = 0;
                d.metadata_revision += 1;
            }
            1 => {
                let mut d = device.lock().unwrap();
                d.boot += 1;
            }
            2 => {
                let mut d = device.lock().unwrap();
                d.generation += 1;
            }
            _ => {
                service
                    .request(UsbRequest::Release {
                        route: route.clone(),
                        client_id: "editor-a".into(),
                    })
                    .unwrap();
                claim(&service, &route);
            }
        }
        reject_without_write(&service, &device, &plan);
        service.shutdown();
    }
}

#[test]
fn configuration_approval_binds_service_and_honors_final_admission() {
    let (service, device) = setup();
    let route = connect(&service).route.unwrap();
    claim(&service, &route);
    let plan = prepare(&service, &route, true);
    let (replacement, replacement_device) = setup();
    let replacement_route = connect(&replacement).route.unwrap();
    claim(&replacement, &replacement_route);
    reject_without_write(&replacement, &replacement_device, &plan);
    let before = destructive_writes(&device);
    let error = service
        .apply_configuration_approval(
            &plan,
            Arc::new(|| Err("Approval expired at final worker admission.".into())),
        )
        .unwrap_err();
    assert_eq!(error, "Approval expired at final worker admission.");
    assert_eq!(destructive_writes(&device), before);
    // Denial does not mutate the target; a still-valid authority may admit it.
    service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .unwrap();
    service.shutdown();
    replacement.shutdown();
}

#[test]
fn configuration_approval_accepts_delayed_approval_with_the_same_live_deadline() {
    let (service, device) = setup();
    let route = connect(&service).route.unwrap();
    claim(&service, &route);
    let plan = prepare(&service, &route, true);
    // Firmware sends the absolute claim_expires_ms deadline, not a countdown.
    // Waiting alone must not invalidate an unchanged, still-live claim.
    thread::sleep(Duration::from_millis(25));
    service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .unwrap();
    assert_eq!(destructive_writes(&device), 1);
    service.shutdown();
}

#[test]
fn configuration_approval_requires_the_exact_existing_requester_and_route() {
    let (service, device) = setup();
    let route = connect(&service).route.unwrap();
    assert!(service
        .prepare_configuration_approval("key", route.clone(), "editor-a", true)
        .is_err());
    claim(&service, &route);
    assert!(service
        .prepare_configuration_approval("key", route.clone(), "editor-b", false)
        .is_err());
    let mut stale = route.clone();
    stale.connection_generation += 1;
    assert!(service
        .prepare_configuration_approval("key", stale, "editor-a", true)
        .err()
        .unwrap()
        .contains("changed"));
    assert_eq!(destructive_writes(&device), 0);
    service.shutdown();
}

#[test]
fn configuration_approval_firmware_revision_guard_closes_final_admission_race() {
    let (service, device) = setup();
    let route = connect(&service).route.unwrap();
    claim(&service, &route);
    let plan = prepare(&service, &route, true);
    let source = device.clone();
    let error = service
        .apply_configuration_approval(
            &plan,
            Arc::new(move || {
                let mut d = source.lock().unwrap();
                d.metadata_revision += 1;
                d.draft["name"] = json!("External draft");
                d.dirty = true;
                Ok(())
            }),
        )
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert_eq!(device.lock().unwrap().draft["name"], "External draft");
    assert_eq!(
        destructive_writes(&device),
        1,
        "guard rejection must never retry"
    );
    service.shutdown();
}

#[test]
fn configuration_approval_lost_reply_is_uncertain_and_never_retried() {
    for reset in [false, true] {
        let (service, device) = setup();
        let route = connect(&service).route.unwrap();
        claim(&service, &route);
        let plan = prepare(&service, &route, reset);
        device.lock().unwrap().drop_command = Some(
            if reset {
                "config reset "
            } else {
                "config discard "
            }
            .into(),
        );
        let error = service
            .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
            .unwrap_err();
        assert!(
            error.starts_with(USB_CONFIGURATION_OUTCOME_UNCERTAIN),
            "{error}"
        );
        assert_eq!(destructive_writes(&device), 1);
        assert!(!service.snapshot().connected);
        assert_eq!(
            device.lock().unwrap().opens,
            1,
            "uncertainty must not reconnect"
        );
        service.shutdown();
    }
}

#[test]
fn configuration_approval_newer_metadata_after_a_confirmed_reply_is_uncertain() {
    fn newer_metadata(device: &mut Device) {
        // RX receives this notice before the command reply. Its next revision
        // represents a coalesced transition newer than the successful reset.
        // Do not alter the source guard revision: the reset itself succeeds.
        device.metadata_sequence += 1;
        let mut frame = device.metadata_frame("change");
        frame["revision"] = json!(device.metadata_revision + 2);
        frame["state"]["dirty"] = json!(true);
        device
            .stream_pipe
            .as_ref()
            .unwrap()
            .send(format!("@meta {frame}\r\n").as_bytes());
    }
    let (service, device) = setup();
    let route = connect(&service).route.unwrap();
    claim(&service, &route);
    let plan = prepare(&service, &route, true);
    device.lock().unwrap().before_guard = Some(newer_metadata);
    let error = service
        .apply_configuration_approval(&plan, Arc::new(|| Ok(())))
        .unwrap_err();
    assert!(
        error.starts_with(USB_CONFIGURATION_OUTCOME_UNCERTAIN),
        "{error}"
    );
    assert!(error.contains("changed after the command reply"), "{error}");
    assert_eq!(destructive_writes(&device), 1);
    assert!(
        device.lock().unwrap().dirty,
        "the source confirmed reset must not be reported stale"
    );
    service.shutdown();
}
