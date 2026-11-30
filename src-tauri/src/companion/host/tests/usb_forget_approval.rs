use super::*;

fn request() -> Value {
    json!({
        "command":"companion_usb_forget",
        "clientId":"operator",
        "companion":{"companionId":"paired-screen"}
    })
}

#[test]
fn forget_approval_accepts_only_one_valid_companion_identity() {
    assert_eq!(
        ForgetSelection::parse(&request()).unwrap().companion_id,
        "paired-screen"
    );
    for (field, invalid) in [
        ("companionId", json!("")),
        ("companionId", json!("screen/other")),
        ("companionId", json!("bad\nname")),
        ("companionId", json!(false)),
        ("url", json!("https://example.test")),
    ] {
        let mut value = request();
        value["companion"][field] = invalid;
        assert!(ForgetSelection::parse(&value).is_err(), "accepted {field}");
    }
    let mut wrong_command = request();
    wrong_command["command"] = json!("companion_usb_disarm");
    assert!(ForgetSelection::parse(&wrong_command).is_err());
}

#[test]
fn preview_does_not_initialize_services_or_retained_host_state() {
    let runtime = Runtime::new(
        None,
        Arc::new(CompanionProvider::new(Arc::new(|| 1))),
    );
    assert!(runtime
        .usb_forget_approval_preview(&request())
        .err()
        .unwrap()
        .contains("USB detection"));
    assert!(runtime.services.get().is_none());
    assert!(runtime.metadata.get().is_none());
    assert!(runtime
        .request_external(&request())
        .err()
        .unwrap()
        .contains("desktop approval"));
    assert!(runtime.services.get().is_none());
    runtime.shutdown();
}

#[test]
fn paired_approval_compares_full_runtime_and_device_identity() {
    let paired = PairedEsp32 {
        host_token: "runtime:2".into(),
        host_id: "host-1".into(),
        companion_id: "screen".into(),
        name: "Screen".into(),
    };
    assert_eq!(paired.clone(), paired);
    let mut changed = paired.clone();
    changed.host_token = "runtime:3".into();
    assert_ne!(paired, changed);
}
