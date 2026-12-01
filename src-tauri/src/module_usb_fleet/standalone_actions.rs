use super::*;

impl Fleet {
    pub(crate) fn standalone_action_read(&self, key: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("The standalone USB action route changed; the fleet has stopped.".into());
        }
        let (service, _busy) = self.endpoint(key, "standalone-action-read")
            .map_err(|error| format!("The standalone USB action route changed. {error}"))?;
        self.standalone_action_endpoint(key, &service)?;
        let result = service.standalone_action_read(key, expected);
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(slot) = state.slots.get_mut(key).filter(|slot| slot.owns(&service)) {
            slot.cached = service.snapshot();
        }
        drop(state);
        self.notify_input_wakes(key);
        self.standalone_action_endpoint(key, &service)?;
        bounded_reply(result?)
    }

    fn standalone_action_endpoint(&self, key: &str, service: &Arc<dyn Endpoint>) -> Result<(), String> {
        configuration_approval::topology_guard(
            &self.state.lock().unwrap_or_else(|error| error.into_inner()), key, service,
        ).map_err(|error| format!("The standalone USB action route changed. {error}"))
    }
}
