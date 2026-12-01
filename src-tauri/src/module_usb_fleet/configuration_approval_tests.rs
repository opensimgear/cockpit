use super::*;
use crate::module_usb_fleet::configuration_approval::topology_guard;

type Hook = Mutex<Option<Box<dyn Fn() + Send>>>;
struct NativeEndpoint {
    service: Arc<ModuleUsbService>,
    before: Hook,
    after: Hook,
    receipt: Mutex<Option<UsbSnapshot>>,
}
impl Endpoint for NativeEndpoint {
    fn standalone_action_invoke(&self, key: &str, invocation: &crate::actions::StandaloneInvocation,
        admit: crate::actions::StandaloneAdmission) -> Result<Value, String> {
        if let Some(hook) = self.before.lock().unwrap().take() { hook(); }
        let result = self.service.standalone_action_invoke(key, invocation, admit);
        if let Some(hook) = self.after.lock().unwrap().take() { hook(); }
        result
    }
    fn snapshot(&self) -> UsbSnapshot {
        self.service.snapshot()
    }
    fn request(&self, request: UsbRequest) -> Result<UsbSnapshot, String> {
        self.service.request(request)
    }
    fn shutdown(&self) {
        self.service.shutdown();
    }
    fn standalone_action_read(&self, key: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
        let result = self.service.standalone_action_read(key, expected);
        if let Some(hook) = self.after.lock().unwrap().take() {
            hook();
        }
        result
    }
    fn prepare_configuration_approval(
        &self,
        key: &str,
        route: UsbRouteToken,
        requester: &str,
        reset: bool,
    ) -> Result<module_usb::UsbConfigurationApproval, String> {
        self.service
            .prepare_configuration_approval(key, route, requester, reset)
    }
    fn apply_configuration_approval(
        &self,
        plan: &module_usb::UsbConfigurationApproval,
        admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
    ) -> Result<UsbSnapshot, String> {
        if let Some(hook) = self.before.lock().unwrap().take() {
            hook();
        }
        let result = self.service.apply_configuration_approval(plan, admit);
        if let Ok(snapshot) = &result {
            *self.receipt.lock().unwrap() = Some(snapshot.clone());
        }
        if let Some(hook) = self.after.lock().unwrap().take() {
            hook();
        }
        result
    }
}

#[test]
fn standalone_action_fleet_reads_native_worker_and_rejects_lost_topology() {
    let (fleet, key, _, endpoint, writes) = native_fixture();
    let evidence = fleet.standalone_action_read(&key, None).unwrap();
    let hash = evidence["expectedRouteHash"].as_str().unwrap();
    let revision = evidence["catalogueRevision"].as_u64().unwrap();
    assert_eq!(evidence["status"], "ready");
    assert_eq!(fleet.standalone_action_read(&key, Some((hash, revision))).unwrap(), evidence);
    let state = fleet.state.clone();
    let changed_key = key.clone();
    *endpoint.after.lock().unwrap() = Some(Box::new(move || {
        state.lock().unwrap().slots.get_mut(&changed_key).unwrap().present = false;
    }));
    assert!(fleet.standalone_action_read(&key, Some((hash, revision))).unwrap_err().contains("changed"));
    assert!(fleet.standalone_action_read(&key, None).unwrap_err().contains("changed"));
    assert_eq!(writes(), 0);
    fleet.shutdown();
    assert!(fleet.standalone_action_read(&key, None).unwrap_err().contains("changed"));
}

#[test]
fn standalone_action_fleet_rechecks_topology_at_admission_and_preserves_uncertain_write() {
    for after_write in [false, true] {
        let (fleet, key, _, endpoint, _) = native_fixture();
        let evidence = fleet.standalone_action_read(&key, None).unwrap();
        let invocation = crate::actions::StandaloneInvocation {
            expected_route_hash: evidence["expectedRouteHash"].as_str().unwrap().into(),
            catalogue_revision: evidence["catalogueRevision"].as_u64().unwrap(),
            action_id: "led.boolean.set_enabled".into(), values: json!([true]),
        };
        let state = fleet.state.clone();
        let changed_key = key.clone();
        let change: Box<dyn Fn() + Send> = Box::new(move || {
            state.lock().unwrap().slots.get_mut(&changed_key).unwrap().ambiguous = true;
        });
        if after_write { *endpoint.after.lock().unwrap() = Some(change); }
        else { *endpoint.before.lock().unwrap() = Some(change); }
        let admitted = Arc::new(AtomicBool::new(false));
        let called = admitted.clone();
        let error = fleet.standalone_action_invoke(&key, &invocation, Arc::new(move || {
            called.store(true, Ordering::SeqCst);
            Ok(())
        })).unwrap_err();
        if after_write {
            assert_eq!(error, crate::actions::STANDALONE_OUTCOME_UNCERTAIN);
        } else { assert!(error.contains("changed"), "{error}"); }
        assert_eq!(admitted.load(Ordering::SeqCst), after_write);
        let snapshot = endpoint.snapshot();
        assert_eq!(snapshot.actions.unwrap()["states"][0]["values"], json!([after_write]));
    }
}
fn native_fixture() -> (
    Arc<Fleet>,
    String,
    UsbRouteToken,
    Arc<NativeEndpoint>,
    Arc<dyn Fn() -> usize + Send + Sync>,
) {
    let (service, route, writes) = module_usb::tests::configuration_approval_fixture();
    let endpoint = Arc::new(NativeEndpoint {
        service,
        before: Mutex::new(None),
        after: Mutex::new(None),
        receipt: Mutex::new(None),
    });
    let create = endpoint.clone();
    let fleet = Arc::new(Fleet::with_create(
        Arc::new(|| Ok(vec![port("COM8", false)])),
        false,
        Arc::new(move || create.clone()),
    ));
    let key = fleet.scan().unwrap()[0].key.clone();
    fleet
        .state
        .lock()
        .unwrap()
        .slots
        .get_mut(&key)
        .unwrap()
        .service = Some(endpoint.clone());
    (fleet, key, route, endpoint, writes)
}

#[test]
fn configuration_approval_fleet_returns_exact_worker_receipt_for_reset_and_discard() {
    for reset in [false, true] {
        let (fleet, key, route, endpoint, writes) = native_fixture();
        let plan = fleet
            .prepare_configuration_approval(&key, route.clone(), "editor-a", reset)
            .unwrap();
        assert_eq!(plan.route(), &route);
        assert_eq!(writes(), 0);
        let current_key = key.clone();
        let current_route = route.clone();
        let response = fleet
            .apply_configuration_approval(
                &plan,
                Arc::new(move |slots| {
                    let slot = slots.iter().find(|slot| slot.key == current_key).unwrap();
                    assert!(slot.admissible);
                    assert_eq!(slot.snapshot.route.as_ref(), Some(&current_route));
                    Ok(())
                }),
            )
            .unwrap();
        assert_eq!(writes(), 1);
        assert_eq!(
            response["module"]["snapshot"],
            json!(endpoint.receipt.lock().unwrap().as_ref().unwrap())
        );
        assert_eq!(response["module"]["key"], key);
        assert_eq!(response["module"]["admissible"], true);
        assert_eq!(
            fleet.state.lock().unwrap().slots[&key].cached.draft,
            endpoint.snapshot().draft
        );
    }
}

#[test]
fn configuration_approval_fleet_preserves_confirmed_receipt_after_topology_loss() {
    for remove in [false, true] {
        let (fleet, key, route, endpoint, writes) = native_fixture();
        let plan = fleet
            .prepare_configuration_approval(&key, route, "editor-a", true)
            .unwrap();
        let state = fleet.state.clone();
        let changed_key = key.clone();
        *endpoint.after.lock().unwrap() = Some(Box::new(move || {
            let mut state = state.lock().unwrap();
            if remove {
                state.slots.remove(&changed_key);
            } else {
                state.slots.get_mut(&changed_key).unwrap().present = false;
            }
        }));
        let response = fleet
            .apply_configuration_approval(&plan, Arc::new(|_| Ok(())))
            .unwrap();
        assert_eq!(writes(), 1);
        assert_eq!(response["module"]["admissible"], false);
        assert_eq!(
            response["module"]["snapshot"],
            json!(endpoint.receipt.lock().unwrap().as_ref().unwrap())
        );
        assert_eq!(response["module"]["snapshot"]["draft"]["dirty"], true);
    }
}

#[test]
fn configuration_approval_fleet_rechecks_topology_inside_worker_before_admission() {
    let (fleet, key, route, endpoint, writes) = native_fixture();
    let plan = fleet
        .prepare_configuration_approval(&key, route, "editor-a", true)
        .unwrap();
    let state = fleet.state.clone();
    let changed_key = key.clone();
    *endpoint.before.lock().unwrap() = Some(Box::new(move || {
        state
            .lock()
            .unwrap()
            .slots
            .get_mut(&changed_key)
            .unwrap()
            .ambiguous = true;
    }));
    let admitted = Arc::new(AtomicBool::new(false));
    let called = admitted.clone();
    let error = fleet
        .apply_configuration_approval(
            &plan,
            Arc::new(move |_| {
                called.store(true, Ordering::SeqCst);
                Ok(())
            }),
        )
        .unwrap_err();
    assert!(error.contains("changed"), "{error}");
    assert!(!admitted.load(Ordering::SeqCst));
    assert_eq!(writes(), 0);
}

#[test]
fn configuration_approval_fleet_rejects_absent_endpoints_and_closed_fleets_without_writes() {
    let (fleet, key, route, _, writes) = native_fixture();
    let plan = fleet
        .prepare_configuration_approval(&key, route.clone(), "editor-a", true)
        .unwrap();
    fleet
        .state
        .lock()
        .unwrap()
        .slots
        .get_mut(&key)
        .unwrap()
        .present = false;
    assert!(fleet
        .apply_configuration_approval(&plan, Arc::new(|_| Ok(())))
        .unwrap_err()
        .contains("changed"));
    assert!(fleet
        .prepare_configuration_approval(&key, route.clone(), "editor-a", true)
        .is_err());
    fleet.closed.store(true, Ordering::Release);
    assert!(fleet
        .prepare_configuration_approval(&key, route, "editor-a", true)
        .is_err());
    assert!(fleet
        .apply_configuration_approval(&plan, Arc::new(|_| Ok(())))
        .unwrap_err()
        .contains("changed"));
    assert_eq!(writes(), 0);
    // Restore normal shutdown so the fixture closes the live worker.
    fleet.closed.store(false, Ordering::Release);
}

#[test]
fn configuration_approval_topology_guard_requires_same_live_admissible_worker() {
    let (fleet, _, _) = fixture(vec![port("COM8", false)], false);
    let module = connect(&fleet, "COM8");
    let key = module["key"].as_str().unwrap();
    let mut state = fleet.state.lock().unwrap();
    let service = state.slots[key].service.clone().unwrap();
    assert!(topology_guard(&state, key, &service).is_ok());
    let replacement: Arc<dyn Endpoint> = Arc::new(Fake::default());
    assert!(topology_guard(&state, key, &replacement)
        .unwrap_err()
        .contains("changed"));
    assert!(topology_guard(&state, "missing", &service).is_err());
    state.diagnostic = Some("uncertain discovery".into());
    assert!(topology_guard(&state, key, &service).is_err());
    state.diagnostic = None;
    state.slots.get_mut(key).unwrap().present = false;
    assert!(topology_guard(&state, key, &service).is_err());
    state.slots.get_mut(key).unwrap().present = true;
    state.slots.get_mut(key).unwrap().ambiguous = true;
    assert!(topology_guard(&state, key, &service).is_err());
    state.slots.get_mut(key).unwrap().ambiguous = false;
    state.slots.get_mut(key).unwrap().reconciliation = Reconciliation::PortLost;
    assert!(topology_guard(&state, key, &service).is_err());
    state.slots.get_mut(key).unwrap().reconciliation = Reconciliation::Idle;
    state.slots[key].closing.store(true, Ordering::Release);
    assert!(topology_guard(&state, key, &service).is_err());
    state.slots[key].closing.store(false, Ordering::Release);
    assert!(topology_guard(&state, key, &service).is_ok());
}
