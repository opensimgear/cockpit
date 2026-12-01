use super::*;

impl Fleet {
    pub(crate) fn standalone_action_invoke(&self, key: &str,
        invocation: &crate::actions::StandaloneInvocation, admit: crate::actions::StandaloneAdmission,
    ) -> Result<Value, String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("The standalone USB action route changed; the fleet has stopped.".into());
        }
        let (service, _busy) = self.endpoint(key, "standalone-action-invoke")
            .map_err(|error| format!("The standalone USB action route changed. {error}"))?;
        self.standalone_action_endpoint(key, &service)?;
        let state = self.state.clone();
        let endpoint = service.clone();
        let expected_key = key.to_owned();
        let admission = Arc::new(move || {
            configuration_approval::topology_guard(
                &state.lock().unwrap_or_else(|error| error.into_inner()), &expected_key, &endpoint,
            )?;
            admit()?;
            configuration_approval::topology_guard(
                &state.lock().unwrap_or_else(|error| error.into_inner()), &expected_key, &endpoint,
            )
        });
        let result = service.standalone_action_invoke(key, invocation, admission);
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(slot) = state.slots.get_mut(key).filter(|slot| slot.owns(&service)) {
            slot.cached = service.snapshot();
        }
        drop(state);
        self.notify_input_wakes(key);
        // Native errors already distinguish definitive pre-wire failures from
        // uncertain wire outcomes. A verified receipt still needs this topology.
        let receipt = result?;
        self.standalone_action_endpoint(key, &service)
            .map_err(|_| crate::actions::STANDALONE_OUTCOME_UNCERTAIN.to_owned())?;
        bounded_reply(receipt)
    }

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
