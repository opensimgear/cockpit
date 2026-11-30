//! Fleet topology admission for native-only reset/discard approvals.
use super::*;
use module_usb::UsbConfigurationApproval;

impl Fleet {
    pub(crate) fn prepare_configuration_approval(
        &self,
        key: &str,
        route: UsbRouteToken,
        requester: &str,
        reset: bool,
    ) -> Result<UsbConfigurationApproval, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("USB module fleet has stopped.".into());
        }
        let (service, _busy) = self.endpoint(key, "native-configuration-approval")?;
        let plan = service.prepare_configuration_approval(key, route, requester, reset)?;
        self.configuration_endpoint_guard(key, &service)?;
        Ok(plan)
    }
    pub(crate) fn apply_configuration_approval(
        &self,
        plan: &UsbConfigurationApproval,
        admit: Arc<dyn Fn(&[SlotSnapshot]) -> Result<(), String> + Send + Sync>,
    ) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("USB configuration endpoint changed; the fleet has stopped.".into());
        }
        let key = plan.key();
        let (service, _busy) = self
            .endpoint(key, "native-configuration-approval")
            .map_err(|error| format!("USB configuration endpoint changed. {error}"))?;
        let mut receipt = self
            .snapshots()
            .into_iter()
            .find(|slot| slot.key == key)
            .ok_or("USB configuration endpoint changed before admission.")?;
        let state = self.state.clone();
        let worker = service.clone();
        let expected_key = key.to_owned();
        let admission = Arc::new(move || {
            let state = state.lock().unwrap_or_else(|p| p.into_inner());
            topology_guard(&state, &expected_key, &worker)?;
            let slots = state
                .slots
                .iter()
                .map(|(key, slot)| snapshot(key, slot, state.diagnostic.as_deref()))
                .collect::<Vec<_>>();
            admit(&slots)
        });
        let result = service.apply_configuration_approval(plan, admission);
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(slot) = state.slots.get_mut(key).filter(|slot| slot.owns(&service)) {
            slot.cached = service.snapshot();
        }
        drop(state);
        self.notify_input_wakes(key);
        receipt.snapshot = result?;
        // A confirmed command remains a success even if topology or optional
        // response enrichment changes while its receipt is being published.
        // The receipt always comes from the exact worker that executed it.
        receipt.admissible = self.configuration_endpoint_guard(key, &service).is_ok();
        if receipt.admissible {
            if let Ok(mut response) = self.response(key) {
                response["module"]["snapshot"] = json!(receipt.snapshot);
                return Ok(response);
            }
        }
        Ok(json!({"module": receipt.value()}))
    }
    fn configuration_endpoint_guard(
        &self,
        key: &str,
        service: &Arc<dyn Endpoint>,
    ) -> Result<(), String> {
        topology_guard(
            &self.state.lock().unwrap_or_else(|p| p.into_inner()),
            key,
            service,
        )
    }
}
pub(super) fn topology_guard(
    state: &State,
    key: &str,
    service: &Arc<dyn Endpoint>,
) -> Result<(), String> {
    if state.diagnostic.is_some()
        || !state.slots.get(key).is_some_and(|slot| {
            slot.owns(service)
                && slot.present
                && !slot.ambiguous
                && slot.reconciliation != Reconciliation::PortLost
                && !slot.closing.load(Ordering::Acquire)
        })
    {
        return Err("The USB configuration endpoint changed; prepare a fresh approval.".into());
    }
    Ok(())
}
