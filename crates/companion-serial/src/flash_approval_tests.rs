use super::*;

fn candidate() -> Value {
    json!({"port":"fixture-port","vid":0x303a,"pid":0x1001,"serial":"fixture-device"})
}
fn manager() -> Manager {
    let manager = Manager::default();
    *manager.flash_candidates.lock().unwrap() = vec![candidate()];
    manager
}

#[test]
fn prepared_evidence_rejects_owner_identity_incarnation_and_manager_changes() {
    let manager = manager();
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", None, &rows)
        .unwrap();
    assert_eq!(evidence.summary(), candidate());
    manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .unwrap();
    let mut changed = candidate();
    changed["serial"] = json!("replacement");
    assert!(manager
        .validate_flash_approval_with_rows(&evidence, &json!([changed]))
        .is_err());
    assert!(Manager::default()
        .validate_flash_approval_with_rows(&evidence, &rows)
        .is_err());
    *manager.flash_owner.lock().unwrap() = Some("different-owner".into());
    assert!(manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .is_err());
    *manager.flash_owner.lock().unwrap() = None;
    manager.flash_incarnation.fetch_add(1, Ordering::SeqCst);
    assert!(manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .is_err());
}

#[test]
fn preparation_rejects_missing_physical_identity_and_wrong_owner() {
    let manager = manager();
    let rows = json!([candidate()]);
    assert!(manager
        .prepare_flash_approval_with_rows("fixture-port", Some("other"), &rows)
        .is_err());
    let mut missing = candidate();
    missing["serial"] = Value::Null;
    *manager.flash_candidates.lock().unwrap() = vec![missing.clone()];
    assert!(manager
        .prepare_flash_approval_with_rows("fixture-port", None, &json!([missing]))
        .is_err());
}

#[test]
fn identical_refresh_retains_evidence_but_disappearance_and_reappearance_revoke_it() {
    let manager = manager();
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", None, &rows)
        .unwrap();
    manager.cache_flash_candidates(&[candidate()], None);
    manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .unwrap();
    manager.cache_flash_candidates(&[], None);
    manager.cache_flash_candidates(&[candidate()], None);
    assert!(manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .is_err());
    manager.cache_flash_candidates(&[candidate()], Some("owner"));
    manager
        .prepare_flash_approval_with_rows("fixture-port", Some("owner"), &rows)
        .unwrap();
}

fn firmware() -> Vec<OwnedFirmwareSegment> {
    [(0, 0xe9), (0x8000, 0), (0x10000, 0xe9)]
        .into_iter()
        .map(|(offset, byte)| OwnedFirmwareSegment {
            offset,
            bytes: vec![byte],
        })
        .collect()
}

#[test]
fn final_admission_denial_keeps_link_and_flash_state_untouched() {
    let manager = manager();
    *manager.flash_owner.lock().unwrap() = Some("owner".into());
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", Some("owner"), &rows)
        .unwrap();
    let original = json!({"flashError":"existing error"});
    *manager.flash_state.lock().unwrap() = original.clone();
    let (tx, _rx) = mpsc::sync_channel(1);
    manager.links.lock().unwrap().insert(
        "fixture-port".into(),
        Link {
            forget_fence: Arc::new(Mutex::new(true)),
            port: "fixture-port".into(),
            tx,
            wake: Arc::default(),
            state: Arc::new(Mutex::new(json!({"connected":true}))),
            join: None,
        },
    );
    let mut admissions = 0;
    let result = manager.start_flash_approved_with_rows(
        &evidence,
        firmware(),
        FirmwareTarget::Esp32s3,
        true,
        true,
        || {
            admissions += 1;
            Err("denied".into())
        },
        Arc::new(|effect| effect()),
        &rows,
    );
    assert_eq!(result, Err("denied".into()));
    assert_eq!(admissions, 1);
    assert_eq!(*manager.flash_state.lock().unwrap(), original);
    assert_eq!(manager.links.lock().unwrap().len(), 1);
    manager.flash_incarnation.fetch_add(1, Ordering::SeqCst);
    manager
        .start_flash_approved_with_rows(
            &evidence,
            firmware(),
            FirmwareTarget::Esp32s3,
            true,
            true,
            || {
                admissions += 1;
                Ok(())
            },
            Arc::new(|effect| effect()),
            &rows,
        )
        .unwrap_err();
    assert_eq!(admissions, 1);
}

#[test]
fn deferred_worker_rechecks_authority_identity_and_cancel_before_any_write() {
    let manager = manager();
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", None, &rows)
        .unwrap();
    let allowed = Arc::new(AtomicBool::new(true));
    let permission = allowed.clone();
    let calls = Arc::new(AtomicU64::new(0));
    let counter = calls.clone();
    let boundary = manager.flash_boundary(
        &evidence,
        Arc::new(move |effect| {
            counter.fetch_add(1, Ordering::SeqCst);
            if permission.load(Ordering::SeqCst) {
                effect()
            } else {
                Err("revoked".into())
            }
        }),
    );
    assert_eq!(
        boundary.usb_identity(),
        (0x303a, 0x1001, Some("fixture-device".into()))
    );
    // Connecting/uploading a ROM stub is itself an admitted effect.
    boundary
        .run_with_enumeration(|| Ok(rows.clone()), || Ok(()))
        .unwrap();
    allowed.store(false, Ordering::SeqCst);
    let state = Arc::new(Mutex::new(json!({"waitingForBoot":true})));
    let writes = AtomicU64::new(0);
    let write = || {
        crate::boot_wait::begin_writing(&state)?;
        writes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    };
    assert_eq!(
        boundary.run_with_enumeration(|| Ok(rows.clone()), write),
        Err("revoked".into())
    );
    assert_eq!(state.lock().unwrap()["waitingForBoot"], true);
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    allowed.store(true, Ordering::SeqCst);
    state.lock().unwrap()["cancelRequested"] = json!(true);
    assert_eq!(
        boundary.run_with_enumeration(|| Ok(rows.clone()), write),
        Err("cancelled".into())
    );
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    let observed = calls.load(Ordering::SeqCst);
    let mut changed = candidate();
    changed["pid"] = json!(0x1002);
    assert!(boundary
        .run_with_enumeration(|| Ok(json!([changed])), write)
        .is_err());
    assert_eq!(calls.load(Ordering::SeqCst), observed);
    assert_eq!(writes.load(Ordering::SeqCst), 0);
    assert!(boundary
        .run_with_enumeration(|| Err("enumeration failed".into()), write)
        .is_err());
    assert!(boundary.run(write).is_err());
}

#[test]
fn preparing_while_flashing_or_connected_is_rejected_without_opening_the_port() {
    let manager = manager();
    *manager.flash_state.lock().unwrap() = json!({"flashing":true});
    assert!(manager
        .prepare_flash_approval("fixture-port", None)
        .is_err());
    assert!(manager
        .prepare_flash_approval_with_rows("fixture-port", None, &json!([candidate()]))
        .is_err());
    *manager.flash_state.lock().unwrap() = Value::Null;
    let (tx, _rx) = mpsc::sync_channel(1);
    manager.links.lock().unwrap().insert(
        "fixture-port".into(),
        Link {
            forget_fence: Arc::new(Mutex::new(true)),
            port: "fixture-port".into(),
            tx,
            wake: Arc::default(),
            state: Arc::new(Mutex::new(json!({"connected":true,"port":"fixture-port"}))),
            join: None,
        },
    );
    assert!(manager
        .prepare_flash_approval_with_rows("fixture-port", None, &json!([candidate()]))
        .is_err());
}

#[test]
fn approved_write_outcome_is_marked_atomically_only_after_cancel_check() {
    let state = Arc::new(Mutex::new(
        json!({"waitingForBoot":true,"cancelRequested":true}),
    ));
    assert_eq!(
        crate::boot_wait::begin_writing_with_outcome(&state, true),
        Err("cancelled".into())
    );
    assert!(state.lock().unwrap()["flashWriteStarted"].is_null());
    state.lock().unwrap()["cancelRequested"] = json!(false);
    crate::boot_wait::begin_writing_with_outcome(&state, true).unwrap();
    assert_eq!(state.lock().unwrap()["flashWriteStarted"], true);
    assert_eq!(state.lock().unwrap()["waitingForBoot"], false);
}

#[test]
fn scoped_authorization_retains_policy_guard_until_effect_returns() {
    let manager = manager();
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", None, &rows)
        .unwrap();
    let policy = Arc::new(Mutex::new(true));
    let gate = policy.clone();
    let boundary = manager.flash_boundary(
        &evidence,
        Arc::new(move |effect| {
            let allowed = gate.lock().unwrap();
            if !*allowed {
                return Err("revoked".into());
            }
            effect()
        }),
    );
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let (revoked_tx, revoked_rx) = mpsc::channel();
    let worker = boundary.clone();
    let joined = thread::spawn(move || {
        worker.run_with_enumeration(
            || Ok(rows),
            || {
                entered_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(42)
            },
        )
    });
    entered_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    // The effect owns both serial and policy fences while running.
    assert!(policy.try_lock().is_err());
    assert!(manager.operation.try_lock().is_err());
    let revoke = thread::spawn(move || {
        *policy.lock().unwrap() = false;
        revoked_tx.send(()).unwrap();
    });
    assert!(revoked_rx.try_recv().is_err());
    release_tx.send(()).unwrap();
    assert_eq!(joined.join().unwrap(), Ok(42));
    revoked_rx.recv_timeout(Duration::from_secs(2)).unwrap();
    revoke.join().unwrap();
    assert_eq!(
        boundary.run_with_enumeration(|| Ok(json!([candidate()])), || Ok(0)),
        Err("revoked".into())
    );
}

#[test]
fn scoped_start_denial_keeps_state_untouched_after_consuming_one_shot_admission() {
    let manager = manager();
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", None, &rows)
        .unwrap();
    let mut admitted = false;
    assert_eq!(
        manager.start_flash_approved_with_rows(
            &evidence,
            firmware(),
            FirmwareTarget::Esp32s3,
            false,
            false,
            || {
                admitted = true;
                Ok(())
            },
            Arc::new(|_| Err("revoked".into())),
            &rows
        ),
        Err("revoked".into())
    );
    assert!(admitted);
    assert!(manager.flash_state.lock().unwrap().is_null());
}

#[test]
fn install_catalogue_refresh_preserves_exact_candidate_without_uart_probing() {
    let manager = manager();
    manager.cache_flash_candidates(&[candidate()], Some("owner"));
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", Some("owner"), &rows)
        .unwrap();
    assert_eq!(
        manager.refresh_install_candidates(&rows, Some("owner")),
        vec![candidate()]
    );
    manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .unwrap();
    assert!(manager
        .refresh_install_candidates(&rows, Some("other"))
        .is_empty());
    assert!(manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .is_err());
    manager.cache_flash_candidates(&[candidate()], Some("owner"));
    assert!(manager
        .refresh_install_candidates(&json!([]), Some("owner"))
        .is_empty());
}

#[test]
fn scoped_callback_cannot_silently_skip_or_repeat_effect() {
    let manager = manager();
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", None, &json!([candidate()]))
        .unwrap();
    let skipped = manager.flash_boundary(&evidence, Arc::new(|_| Ok(())));
    assert!(skipped.authorized(|| Ok(7)).is_err());
    let repeated = manager.flash_boundary(
        &evidence,
        Arc::new(|effect| {
            effect()?;
            effect()
        }),
    );
    let mut effects = 0;
    assert!(repeated
        .authorized(|| {
            effects += 1;
            Ok(7)
        })
        .is_err());
    assert_eq!(effects, 1);
}

#[test]
fn connected_paired_link_must_still_claim_the_exact_approved_owner() {
    let manager = manager();
    manager.cache_flash_candidates(&[candidate()], Some("owner"));
    let rows = json!([candidate()]);
    let evidence = manager
        .prepare_flash_approval_with_rows("fixture-port", Some("owner"), &rows)
        .unwrap();
    let (tx, _rx) = mpsc::sync_channel(1);
    let state = Arc::new(Mutex::new(
        json!({"port":"fixture-port","connected":true,"device":{"companionId":"owner"}}),
    ));
    manager.links.lock().unwrap().insert(
        "fixture-port".into(),
        Link {
            forget_fence: Arc::new(Mutex::new(true)),
            port: "fixture-port".into(),
            tx,
            wake: Arc::default(),
            state: state.clone(),
            join: None,
        },
    );
    manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .unwrap();
    state.lock().unwrap()["device"]["companionId"] = json!("replacement-owner");
    assert!(manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .is_err());
    assert!(manager
        .prepare_flash_approval_with_rows("fixture-port", Some("owner"), &rows)
        .is_err());
    state.lock().unwrap()["device"]["companionId"] = Value::Null;
    assert!(manager
        .validate_flash_approval_with_rows(&evidence, &rows)
        .is_err());
}
