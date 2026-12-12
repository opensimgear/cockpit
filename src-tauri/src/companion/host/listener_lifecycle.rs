use super::*;

impl Runtime {
    pub(super) fn services(&self) -> Result<&Services, String> {
        let _listener = self.listener_gate.lock().unwrap_or_else(|p|p.into_inner());
        self.services_locked(true)
    }
    /// Caller holds the lifecycle gate; approved changes initialize services
    /// without first starting the previously saved configuration.
    pub(super) fn services_locked(&self, start_saved: bool) -> Result<&Services, String> {
        if self.stopped.load(Ordering::SeqCst) { return Err("Companion service is stopped.".into()); }
        let initializing = self.services.get().is_none();
        let result = self.services.get_or_init(|| {
                let metadata = self.metadata(true)?;
                let hub = metadata.hub.clone();
                let directory = metadata.directory.clone();
                let build_server = ServerRuntime::with_browser;
                #[cfg(test)]
                let build_server = if self.path.is_none() {
                    // Anonymous unit-test hosts own no persistent credentials.
                    ServerRuntime::with_ephemeral_browser
                } else {
                    build_server
                };
                let server = Arc::new(build_server(hub.clone(), directory.clone(), BROWSER_ASSETS)?);
                let saved_listener=crate::companion_settings::Listener::open(&directory)?;
                let firmware_observation = self.firmware_observation.clone();
                let usb_hub = hub.clone();
                let discovery = self.detection.wake.clone();
                let services=Services {
                    hub, server, directory,
                    saved_listener,
                    panel_cache:Mutex::new(()),
                    usb: osg_companion_serial::Manager::with_observers(Arc::new(move |state| {
                        if let Some(observe) = firmware_observation.get() { observe(state); }
                    }), move || usb_hub.notify_presence(), move || discovery.notify()),
                    usb_setup: Mutex::new(()),
                };
                if start_saved { self.start_saved_listener_locked(&services); }
                Ok(services)
            }).as_ref();
        if initializing {
            self.notify_listener(result.map_err(String::as_str));
            self.wake_pairing_intent();
        }
        result.map_err(Clone::clone)
    }
    pub(super) fn start_saved_listener(&self, services: &Services) -> bool {
        let _listener = self.listener_gate.lock().unwrap_or_else(|p|p.into_inner());
        self.start_saved_listener_locked(services)
    }
    fn start_saved_listener_locked(&self, services: &Services) -> bool {
        if self.stopped.load(Ordering::SeqCst) { return false; }
        if !crate::companion_panels::ready(&services.hub).unwrap_or(false) {
            return false;
        }
        let attempted = services.saved_listener.with_config(|config| {
            let Some(config) = config else { return false; };
            if services.server.status().enabled { return false; }
            if let Err(error) = services.server.start(config) {
                services.server.record_error(format!("Saved companion listener could not start: {error}"));
            }
            true
        });
        if attempted && self.services.get().is_some() { self.notify_listener(Ok(services)); }
        attempted && !services.server.status().enabled
    }
}
