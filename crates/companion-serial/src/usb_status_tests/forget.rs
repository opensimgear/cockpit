use super::*;

#[test]
fn approved_forget_runs_through_existing_worker_and_commits_readback() {
    let fixture = start_worker(None, false);
    let probe = fixture.receive();
    let mut device = json!({"protocolVersion":2,"deviceType":"esp32","statusEvents":true,
        "requestId":probe["requestId"],"companionId":"screen","setupSaved":true,
        "connectionMode":"serial","ssid":"old-wifi","wifiPasswordSaved":true,"status":"offline"});
    fixture.send(device.clone());
    assert_eq!(fixture.receive()["command"], "connect");
    let watch = fixture.receive();
    assert_eq!(watch["command"], "status-watch");
    fixture.wait_field("ready", json!(true));
    let hub = Hub::new(
        "forget-worker-test".into(),
        Arc::new(osg_companion_service::NullSourceSink),
    );
    let offer = hub
        .command(&json!({"command":"companion_pair_offer","kind":"esp32","autoApprove":true}))
        .unwrap();
    assert_eq!(
        hub.handle_serial_wire(
            json!({"type":"pair","companionId":"screen","name":"Screen",
        "secret":offer["secret"]}),
            "fixture-link",
            hub.now_ms()
        )["ok"],
        true
    );
    let manager = Arc::new(Manager::default());
    let (tx, actions) = mpsc::sync_channel(8);
    manager.links.lock().unwrap().insert(
        "COM7".into(),
        Link {
            forget_fence: Arc::new(Mutex::new(true)),
            port: "COM7".into(),
            tx,
            wake: fixture.wake.clone(),
            state: fixture.public.clone(),
            join: None,
        },
    );
    let plan = manager.prepare_usb_forget_approval(&hub, "screen").unwrap();
    let applied = manager.clone();
    let operation =
        thread::spawn(move || applied.usb_forget_approved(&plan, Arc::new(|effect| effect())));
    fixture.command(actions.recv_timeout(Duration::from_secs(2)).unwrap());
    let preflight = fixture.receive();
    assert_eq!(preflight["command"], "status");
    device["requestId"] = preflight["requestId"].clone();
    fixture.send(device.clone());
    assert_eq!(fixture.receive(), json!({"command":"forget"}));
    let readback = fixture.receive();
    assert_eq!(readback["command"], "status");
    assert_ne!(preflight["requestId"], readback["requestId"]);
    device["requestId"] = readback["requestId"].clone();
    device["companionId"] = json!("");
    device["setupSaved"] = json!(false);
    device["ssid"] = json!("");
    device["wifiPasswordSaved"] = json!(false);
    fixture.send(device);
    assert_eq!(operation.join().unwrap().unwrap()["forgotten"], true);
    assert_eq!(fixture.public.lock().unwrap()["device"]["companionId"], "");
    assert_eq!(
        fixture.public.lock().unwrap()["device"]["readyForArm"],
        false
    );
    manager.links.lock().unwrap().clear();
    fixture.command(Action::Stop);
    fixture.handle.join().unwrap().unwrap();
}
