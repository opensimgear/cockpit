use super::*;

fn evidence() -> (Manager, Hub, Arc<Mutex<Value>>, Receiver<Action>) {
    let hub = Hub::new(
        "forget-test".into(),
        Arc::new(osg_companion_service::NullSourceSink),
    );
    let offer = hub
        .command(&json!({"command":"companion_pair_offer","kind":"esp32","autoApprove":true}))
        .unwrap();
    let response = hub.handle_serial_wire(
        json!({"type":"pair","companionId":"screen","name":"Screen",
        "secret":offer["secret"]}),
        "fixture-link",
        hub.now_ms(),
    );
    assert_eq!(response["ok"], true);
    let state = Arc::new(Mutex::new(
        json!({"connected":true,"ready":true,"port":"COM7",
        "_usbForgetEpoch":"worker-1","device":{"companionId":"screen","setupSaved":true,
        "connectionMode":"serial","ssid":"old-wifi","wifiPasswordSaved":true}}),
    ));
    let (tx, rx) = mpsc::sync_channel(8);
    let manager = Manager::default();
    manager.links.lock().unwrap().insert(
        "COM7".into(),
        Link {
            forget_fence: Arc::new(Mutex::new(true)),
            port: "COM7".into(),
            tx,
            wake: Arc::default(),
            state: state.clone(),
            join: None,
        },
    );
    (manager, hub, state, rx)
}

#[test]
fn changed_worker_or_device_state_cannot_queue_forget() {
    let (manager, hub, state, rx) = evidence();
    let plan = manager.prepare_usb_forget_approval(&hub, "screen").unwrap();
    state.lock().unwrap()["_usbForgetEpoch"] = json!("worker-2");
    assert!(manager
        .usb_forget_approved(&plan, Arc::new(|effect| effect()))
        .is_err());
    assert!(rx.try_recv().is_err());
    state.lock().unwrap()["_usbForgetEpoch"] = json!("worker-1");
    state.lock().unwrap()["device"]["ssid"] = json!("replacement");
    assert!(manager
        .usb_forget_approved(&plan, Arc::new(|effect| effect()))
        .is_err());
    assert!(rx.try_recv().is_err());
}

fn begin(
    authorize: FlashAuthorization,
) -> (
    PendingForget,
    Arc<Mutex<Value>>,
    Receiver<Result<Value, String>>,
    Vec<Value>,
) {
    let (manager, hub, state, _) = evidence();
    let plan = manager.prepare_usb_forget_approval(&hub, "screen").unwrap();
    let (reply, result) = mpsc::sync_channel(1);
    let mut records = Vec::new();
    let pending = PendingForget::start(plan, authorize, reply, &state, |value| {
        records.push(value.clone());
        Ok(())
    });
    // The test owns the state independently of Manager's shutdown.
    manager.links.lock().unwrap().clear();
    (pending, state, result, records)
}
fn snapshot(pending: &PendingForget, state: &Arc<Mutex<Value>>) -> Value {
    let mut frame = state.lock().unwrap()["device"].clone();
    frame["protocolVersion"] = json!(2);
    frame["deviceType"] = json!("esp32");
    frame["requestId"] = json!(pending.nonce);
    frame
}

#[test]
fn revocation_and_fresh_device_change_before_write_send_nothing_destructive() {
    for changed in [false, true] {
        let authority: FlashAuthorization = Arc::new(|_| Err("Caller revoked".into()));
        let (mut pending, state, result, mut records) = begin(authority);
        let mut frame = snapshot(&pending, &state);
        if changed {
            frame["ssid"] = json!("new-settings");
        }
        assert!(pending.observe(&frame, &state, |value| {
            records.push(value.clone());
            Ok(())
        }));
        assert!(result.recv().unwrap().is_err());
        assert_eq!(records.len(), 1);
        assert_eq!(records[0]["command"], "status");
    }
}

#[test]
fn timeout_winning_admission_prevents_a_late_write() {
    let (mut pending, state, result, mut records) = begin(Arc::new(|effect| effect()));
    let frame = snapshot(&pending, &state);
    assert!(!pending
        .plan
        .cancel_wait()
        .starts_with(USB_FORGET_OUTCOME_UNCERTAIN));
    pending.observe(&frame, &state, |value| {
        records.push(value.clone());
        Ok(())
    });
    assert!(!result
        .recv()
        .unwrap()
        .unwrap_err()
        .starts_with(USB_FORGET_OUTCOME_UNCERTAIN));
    assert_eq!(records.len(), 1);
}

#[test]
fn native_write_failure_is_uncertain_and_never_retried() {
    let (mut pending, state, result, records) = begin(Arc::new(|effect| effect()));
    let frame = snapshot(&pending, &state);
    let mut attempts = 0;
    pending.observe(&frame, &state, |value| {
        assert_eq!(value, &json!({"command":"forget"}));
        attempts += 1;
        Err("partial write".into())
    });
    assert_eq!(attempts, 1);
    assert_eq!(records.len(), 1);
    assert!(result
        .recv()
        .unwrap()
        .unwrap_err()
        .starts_with(USB_FORGET_OUTCOME_UNCERTAIN));
    assert!(pending.finished());
}

#[test]
fn only_correlated_persisted_deletion_readback_confirms_forget_and_clears_public_state() {
    let (mut pending, state, result, mut records) = begin(Arc::new(|effect| effect()));
    let before = snapshot(&pending, &state);
    pending.observe(&before, &state, |value| {
        records.push(value.clone());
        Ok(())
    });
    assert_eq!(records.len(), 3);
    assert_eq!(records[1], json!({"command":"forget"}));
    assert_eq!(records[2]["command"], "status");
    assert_ne!(records[0]["requestId"], records[2]["requestId"]);
    assert!(result.try_recv().is_err());
    assert!(
        !pending.observe(&json!({"status":"forgotten"}), &state, |_| panic!(
            "no further writes"
        ))
    );
    assert!(!pending.observe(&before, &state, |_| panic!("no replay")));
    let after = json!({"protocolVersion":2,"deviceType":"esp32","requestId":pending.nonce,
        "companionId":"","setupSaved":false,"ssid":"","wifiPasswordSaved":false,"status":"offline","connectionMode":"wifi"});
    assert!(pending.observe(&after, &state, |_| panic!("no further writes")));
    assert_eq!(
        result.recv().unwrap().unwrap(),
        json!({"companionId":"screen","port":"COM7","forgotten":true,"setupSaved":false})
    );
    assert_eq!(state.lock().unwrap()["device"]["companionId"], "");
    assert_eq!(state.lock().unwrap()["device"]["readyForArm"], false);
}

#[test]
fn retained_setup_or_missing_readback_after_write_remains_uncertain() {
    for timeout in [false, true] {
        let (mut pending, state, result, _) = begin(Arc::new(|effect| effect()));
        let before = snapshot(&pending, &state);
        pending.observe(&before, &state, |_| Ok(()));
        if timeout {
            pending.at -= TIMEOUT;
            pending.expire();
        } else {
            let retained = snapshot(&pending, &state);
            pending.observe(&retained, &state, |_| panic!("no retry"));
        }
        assert!(result
            .recv()
            .unwrap()
            .unwrap_err()
            .starts_with(USB_FORGET_OUTCOME_UNCERTAIN));
    }
}

#[test]
fn revoked_pairing_and_replaced_link_fail_before_native_admission() {
    let (manager, hub, state, rx) = evidence();
    let plan = manager.prepare_usb_forget_approval(&hub, "screen").unwrap();
    hub.command(&json!({"command":"companion_revoke","companionId":"screen"}))
        .unwrap();
    assert!(manager
        .usb_forget_approved(&plan, Arc::new(|_| panic!("no authority call")))
        .is_err());
    assert!(rx.try_recv().is_err());
    state.lock().unwrap()["connected"] = json!(false);
}

#[test]
fn lifecycle_revocation_fences_a_queued_worker_before_write() {
    let (manager, hub, state, _) = evidence();
    let plan = manager.prepare_usb_forget_approval(&hub, "screen").unwrap();
    let (reply, result) = mpsc::sync_channel(1);
    let mut pending =
        PendingForget::start(plan, Arc::new(|effect| effect()), reply, &state, |_| Ok(()));
    let before = snapshot(&pending, &state);
    manager.shutdown_port("COM7");
    pending.observe(&before, &state, |_| {
        panic!("a released worker must never write")
    });
    assert!(!result
        .recv()
        .unwrap()
        .unwrap_err()
        .starts_with(USB_FORGET_OUTCOME_UNCERTAIN));
}
