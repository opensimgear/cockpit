use super::*;

fn evidence() -> (Manager, Hub, Arc<Mutex<Value>>, Receiver<Action>) {
    let hub = Hub::new(
        "provision-test".into(),
        Arc::new(osg_companion_service::NullSourceSink),
    );
    let offer = hub
        .command(&json!({"command":"companion_pair_offer","kind":"esp32","autoApprove":true}))
        .unwrap();
    let response = hub.handle_serial_wire(
        json!({"type":"pair","companionId":"screen","name":"Screen","secret":offer["secret"]}),
        "fixture-link",
        hub.now_ms(),
    );
    assert_eq!(response["ok"], true);
    let state = Arc::new(Mutex::new(json!({
        "connected":true,"ready":true,"port":"COM7","_usbForgetEpoch":"worker-1",
        "device":{"companionId":"screen","name":"Screen","setupSaved":true,
        "connectionMode":"wifi","ssid":"old network","wifiPasswordSaved":true,
        "sessionId":"session-1","generation":"generation-1",
        "firmwareVersion":"1.0.0","boardProfile":"sunton-3248s035r"}
    })));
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

fn request_record() -> Value {
    json!({"command":"provision","ssid":"new network","password":"secret",
        "companionId":"screen","name":"Screen","_offerRequest":"00000000-0000-4000-8000-000000000001"})
}

#[test]
fn preview_captures_one_paired_device_and_only_safe_device_fields() {
    let (manager, hub, _, _) = evidence();
    let plan = manager
        .prepare_usb_provision_approval(&hub, "screen")
        .unwrap();
    assert_eq!(plan.port(), "COM7");
    assert_eq!(plan.companion_id(), "screen");
    assert_eq!(plan.device()["ssid"], "old network");
    assert_eq!(plan.device()["wifiPasswordSaved"], true);
    assert!(plan.device().get("password").is_none());
    assert_eq!(plan.summary()["device"]["boardProfile"], "sunton-3248s035r");
}

#[test]
fn stale_link_cannot_queue_or_build_an_approved_record() {
    let (manager, hub, state, rx) = evidence();
    let plan = manager
        .prepare_usb_provision_approval(&hub, "screen")
        .unwrap();
    state.lock().unwrap()["device"]["sessionId"] = json!("replacement-session");
    assert!(manager
        .usb_provision_approved(
            &plan,
            Arc::new(|_| panic!("stale plan must not reach authorization")),
            Box::new(|| panic!("stale plan must not build device credentials")),
        )
        .is_err());
    assert!(rx.try_recv().is_err());
}

fn start_pending(
    authorize: FlashAuthorization,
    build: impl FnOnce() -> Result<Value, String> + Send + 'static,
) -> (
    PendingProvision,
    Arc<Mutex<Value>>,
    Receiver<Result<Value, String>>,
    Vec<Value>,
) {
    let (manager, hub, state, _) = evidence();
    let plan = manager
        .prepare_usb_provision_approval(&hub, "screen")
        .unwrap();
    let (reply, result) = mpsc::sync_channel(1);
    let mut frames = Vec::new();
    let pending =
        PendingProvision::start(plan, authorize, Box::new(build), reply, &state, |value| {
            frames.push(value.clone());
            Ok(())
        });
    manager.links.lock().unwrap().clear();
    (pending, state, result, frames)
}

fn fresh_status(pending: &PendingProvision, state: &Arc<Mutex<Value>>) -> Value {
    let mut frame = state.lock().unwrap()["device"].clone();
    frame["protocolVersion"] = json!(2);
    frame["deviceType"] = json!("esp32");
    frame["requestId"] = json!(pending.nonce);
    frame
}

#[test]
fn denied_or_stale_provision_does_not_build_or_write_a_record() {
    let builds = Arc::new(AtomicU64::new(0));
    let called = builds.clone();
    let (mut pending, state, result, mut frames) =
        start_pending(Arc::new(|_| Err("Caller revoked".into())), move || {
            called.fetch_add(1, Ordering::SeqCst);
            Ok(request_record())
        });
    let frame = fresh_status(&pending, &state);
    pending.observe(&frame, &state, |_| {
        panic!("authorization denial must not write")
    });
    assert_eq!(builds.load(Ordering::SeqCst), 0);
    assert!(result.recv().unwrap().is_err());
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0]["command"], "status");
}

#[test]
fn approved_manager_routes_one_record_to_the_captured_worker() {
    let (manager, hub, state, rx) = evidence();
    let plan = manager
        .prepare_usb_provision_approval(&hub, "screen")
        .unwrap();
    std::thread::scope(|scope| {
        let worker = scope.spawn(move || {
            let Action::ProvisionApproved(plan, authorize, record, reply) =
                rx.recv_timeout(Duration::from_secs(2)).unwrap()
            else {
                panic!("expected one approved setup action")
            };
            let mut frames = Vec::new();
            let mut pending =
                PendingProvision::start(plan, authorize, record, reply, &state, |frame| {
                    frames.push(frame.clone());
                    Ok(())
                });
            assert!(!pending.finished());
            assert!(pending.delay() <= TIMEOUT);
            assert!(
                pending.observe(&fresh_status(&pending, &state), &state, |frame| {
                    frames.push(frame.clone());
                    Ok(())
                })
            );
            assert!(pending.finished());
            assert_eq!(frames.len(), 2);
            assert_eq!(frames[0]["command"], "status");
            assert_eq!(frames[1]["command"], "provision");
            assert!(rx.try_recv().is_err());
        });
        let authorize: FlashAuthorization = Arc::new(|effect| effect());
        let result = manager
            .usb_provision_approved(&plan, authorize.clone(), Box::new(|| Ok(request_record())))
            .unwrap();
        assert_eq!(result["started"], true);
        assert!(manager
            .usb_provision_approved(
                &plan,
                authorize,
                Box::new(|| panic!("replay built another record"))
            )
            .is_err());
        worker.join().unwrap();
    });
}

#[test]
fn failed_serial_write_reports_uncertainty_without_retry() {
    let (mut pending, state, result, mut frames) =
        start_pending(Arc::new(|effect| effect()), || Ok(request_record()));
    assert!(
        pending.observe(&fresh_status(&pending, &state), &state, |value| {
            frames.push(value.clone());
            Err("USB write failed".into())
        })
    );
    assert!(result
        .recv()
        .unwrap()
        .unwrap_err()
        .starts_with(USB_PROVISION_OUTCOME_UNCERTAIN));
    assert!(pending.take_followup().is_none());
    assert_eq!(frames.len(), 2);
}

#[test]
fn timeout_before_authorized_write_prevents_a_late_record() {
    let (mut pending, state, result, mut frames) =
        start_pending(Arc::new(|effect| effect()), || Ok(request_record()));
    assert!(!pending
        .cancel_wait()
        .starts_with(USB_PROVISION_OUTCOME_UNCERTAIN));
    pending.observe(&fresh_status(&pending, &state), &state, |value| {
        frames.push(value.clone());
        Ok(())
    });
    assert!(result.recv().unwrap().unwrap_err().contains("cancelled"));
    assert_eq!(frames.len(), 1);
}

#[test]
fn approved_record_is_built_once_and_private_offer_id_never_reaches_device() {
    let builds = Arc::new(AtomicU64::new(0));
    let called = builds.clone();
    let (mut pending, state, result, mut frames) =
        start_pending(Arc::new(|effect| effect()), move || {
            called.fetch_add(1, Ordering::SeqCst);
            Ok(request_record())
        });
    let frame = fresh_status(&pending, &state);
    assert!(pending.observe(&frame, &state, |value| {
        frames.push(value.clone());
        Ok(())
    }));
    assert_eq!(builds.load(Ordering::SeqCst), 1);
    assert_eq!(frames.len(), 2);
    assert_eq!(frames[1]["command"], "provision");
    assert!(frames[1].get("_offerRequest").is_none());
    assert_eq!(
        pending.take_followup().unwrap().offer_request,
        "00000000-0000-4000-8000-000000000001"
    );
    assert_eq!(result.recv().unwrap().unwrap()["started"], true);
}
