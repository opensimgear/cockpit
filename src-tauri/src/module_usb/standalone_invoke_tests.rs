use super::*;
use crate::actions::{StandaloneInvocation, STANDALONE_OUTCOME_UNCERTAIN};
use std::sync::atomic::AtomicUsize;

const KEY: &str = "physical:module";

fn invocation(service: &ModuleUsbService) -> StandaloneInvocation {
    let evidence = service.standalone_action_read(KEY, None).unwrap();
    StandaloneInvocation {
        expected_route_hash: evidence["expectedRouteHash"].as_str().unwrap().into(),
        catalogue_revision: evidence["catalogueRevision"].as_u64().unwrap(),
        action_id: "led.boolean.set_enabled".into(),
        values: json!([true]),
    }
}
fn count(device: &Arc<Mutex<Device>>) -> usize {
    device.lock().unwrap().writes.iter().filter(|command| command.starts_with("action invoke ")).count()
}

#[test]
fn standalone_invoke_uses_native_validation_and_returns_verified_projected_receipt() {
    let (service, device) = setup();
    let route = connect(&service).route.unwrap();
    let invocation = invocation(&service);
    let before = device.lock().unwrap().writes.len();
    let native = device.clone();
    let receipt = service.standalone_action_invoke(KEY, &invocation, Arc::new(move || {
        let writes = native.lock().unwrap().writes.clone();
        assert!(writes[before..].iter().any(|command| command.starts_with("action describe ")));
        assert_eq!(count(&native), 0);
        Ok(())
    })).unwrap();
    assert_eq!(receipt, json!({"actionId":invocation.action_id,"values":[true],"catalogueRevision":invocation.catalogue_revision,"boot":route.boot}));
    assert_eq!(count(&device), 1);
    assert!(device.lock().unwrap().led);
}

#[test]
fn standalone_invoke_denied_stale_or_invalid_requests_do_not_write() {
    for mode in 0..5 {
        let (service, device) = setup();
        connect(&service);
        let mut invocation = invocation(&service);
        match mode {
            1 => invocation.expected_route_hash = "sha256:stale".into(),
            2 => invocation.values = json!(["not boolean"]),
            3 => invocation.action_id = "unknown.action".into(),
            4 => device.lock().unwrap().ownership = false,
            _ => {}
        }
        let admitted = Arc::new(AtomicUsize::new(0));
        let calls = admitted.clone();
        let error = service.standalone_action_invoke(KEY, &invocation, Arc::new(move || {
            calls.fetch_add(1, Ordering::SeqCst);
            Err("Operator denied the action.".into())
        })).unwrap_err();
        assert!(!error.is_empty());
        assert_eq!(admitted.load(Ordering::SeqCst), usize::from(mode == 0));
        assert_eq!(count(&device), 0);
        assert!(!device.lock().unwrap().led);
    }
}

#[test]
fn standalone_invoke_never_retries_lost_or_invalid_native_receipts_or_bypasses_leases() {
    for mode in 0..3 {
        let (service, device) = setup();
        connect(&service);
        let invocation = invocation(&service);
        match mode {
            0 => device.lock().unwrap().drop_command = Some("action invoke ".into()),
            1 => device.lock().unwrap().response_override = Some(("action invoke ".into(),
                json!({"ok":true,"schemaVersion":1,"catalogueRevision":1,"id":"wrong.action","values":[true]}))),
            _ => device.lock().unwrap().token = Some(TOKEN.into()),
        }
        let error = service.standalone_action_invoke(KEY, &invocation, Arc::new(|| Ok(()))).unwrap_err();
        assert_eq!(error, if mode == 2 { crate::actions::STANDALONE_OUTPUT_OWNED } else { STANDALONE_OUTCOME_UNCERTAIN });
        assert_eq!(count(&device), 1);
        assert_eq!(device.lock().unwrap().led, mode != 2);
    }
}
