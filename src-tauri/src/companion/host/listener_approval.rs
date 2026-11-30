use super::*;
use crate::companion_settings::{Listener, ListenerObservation, observe_listener, validate_listener};

/// Native capture of the exact observed settings and typed requested change.
/// Callers can display it, but cannot replace the approved configuration.
#[derive(Clone)]
pub(crate) struct ListenerApproval {
    owner: String,
    requester: String,
    previous: ListenerObservation,
    requested: Option<ServerConfig>,
}

impl ListenerApproval {
    pub(crate) fn revision(&self) -> u64 { self.previous.revision }
    pub(crate) fn requester(&self) -> &str { &self.requester }
    pub(crate) fn command(&self) -> &'static str {
        if self.requested.is_some() { "companion_enable" } else { "companion_disable" }
    }
    pub(crate) fn summary(&self) -> String {
        fn describe(config: &Option<ServerConfig>) -> String {
            match config {
                Some(config) => format!("{}, advertised host {}, discovery {}", config.bind,
                    config.advertised_host.escape_debug(), if config.discovery { "on" } else { "off" }),
                None => "disabled".into(),
            }
        }
        let text = format!("Current revision {} {}\nRequested {}", self.revision(),
            describe(&self.previous.config), describe(&self.requested));
        // Escaped invisible characters can expand a bounded hostname. Preserve
        // its full spelling within the native dialog's per-line display budget.
        text.lines().flat_map(|line| {
            let chars: Vec<_> = line.chars().collect();
            chars.chunks(450).map(|chunk|chunk.iter().collect::<String>()).collect::<Vec<_>>()
        }).collect::<Vec<_>>().join("\n")
    }
}

impl Runtime {
    fn listener_directory(&self) -> Option<&std::path::Path> {
        self.metadata.get().map(|metadata| metadata.directory.as_path()).or(self.path.as_deref())
    }

    pub(crate) fn listener_approval_preview(&self, request: &Value) -> Result<ListenerApproval, String> {
        self.listener_plan(request, true)
    }

    fn listener_plan(&self, request: &Value, strict: bool) -> Result<ListenerApproval, String> {
        if self.stopped.load(Ordering::SeqCst) { return Err("Companion service is stopped.".into()); }
        let requester = request["clientId"].as_str().filter(|id| !id.is_empty())
            .ok_or("Missing local operator identity.")?.to_owned();
        let payload = request["companion"].as_object().ok_or("Companion operator payload must be an object.")?;
        let expected = payload.get("expectedSettingsRevision").map(|value|
            value.as_u64().ok_or("Invalid listener revision.")).transpose()?;
        if strict && expected.is_none() { return Err("Missing expected listener settings revision.".into()); }
        let requested = match request["command"].as_str() {
            Some("companion_enable") => {
                if strict && payload.keys().any(|key| !["expectedSettingsRevision", "address", "port", "advertisedHost", "discovery"].contains(&key.as_str())) {
                    return Err("Unexpected companion listener settings field.".into());
                }
                let address: IpAddr = payload.get("address").and_then(Value::as_str)
                    .ok_or("Choose a listen IP address.")?.parse().map_err(|_| "Listen address must be an IP address.")?;
                let port = payload.get("port").and_then(Value::as_u64).filter(|port| (1024..=65535).contains(port))
                    .ok_or("Choose a port from 1024 to 65535.")? as u16;
                let advertised_host = payload.get("advertisedHost").and_then(Value::as_str)
                    .filter(|host| !host.is_empty() && host.len() <= 253).ok_or("Choose the address companions can reach.")?.to_owned();
                if strict && payload.get("discovery").and_then(Value::as_bool).is_none() {
                    return Err("Listener discovery must be a boolean.".into());
                }
                let config = ServerConfig { bind:SocketAddr::new(address, port), advertised_host,
                    discovery:payload.get("discovery") == Some(&Value::Bool(true)) };
                validate_listener(&config)?;
                Some(config)
            }
            Some("companion_disable") => {
                if strict && payload.keys().any(|key| key != "expectedSettingsRevision") {
                    return Err("Unexpected companion listener settings field.".into());
                }
                None
            }
            _ => return Err("Unsupported companion listener change.".into()),
        };
        // Existing-layout observation performs no host, TLS, USB or database initialization.
        let previous = observe_listener(self.listener_directory())?;
        if expected.is_some_and(|revision| revision != previous.revision) {
            return Err("Listener revision conflict. Reload before saving.".into());
        }
        if requested.is_some() && self.services.get().and_then(|result| result.as_ref().ok())
            .is_some_and(|services| services.server.status().enabled) {
            return Err("Companion listener is already enabled.".into());
        }
        Ok(ListenerApproval { owner:self.listener_owner.clone(), requester, previous, requested })
    }

    pub(crate) fn listener_change_admitted(&self, plan: &ListenerApproval, admit: impl Fn() -> Result<(), String>) -> Result<Value, String> {
        let _listener = self.listener_gate.lock().unwrap_or_else(|p|p.into_inner());
        if self.stopped.load(Ordering::SeqCst) { return Err("Companion service is stopped.".into()); }
        if plan.owner != self.listener_owner { return Err("Listener approval belongs to another runtime.".into()); }
        // Denial never initializes metadata, a namespace, or saved transports.
        admit()?;
        let current = observe_listener(self.listener_directory())?;
        if current.revision != plan.previous.revision || serde_json::to_value(&current.config).ok() != serde_json::to_value(&plan.previous.config).ok() {
            return Err("Listener settings changed after preview. Reload before saving.".into());
        }
        if plan.requested.is_some() && self.services.get().and_then(|result| result.as_ref().ok())
            .is_some_and(|services| services.server.status().enabled) {
            return Err("Listener state changed after preview; it is already enabled.".into());
        }
        let directory = match self.listener_directory() {
            Some(directory) => directory.to_owned(),
            None => self.metadata(true)?.directory.clone(),
        };
        let local;
        let saved = if let Some(Ok(services)) = self.services.get() { &services.saved_listener }
            else { local = Listener::open(&directory)?; &local };
        let revision = saved.save_admitted(plan.requested.clone(), &plan.previous, || {
            if self.stopped.load(Ordering::SeqCst) { return Err("Companion service is stopped.".into()); }
            admit()
        })?;
        self.retire_pairing_intent(None);
        // Commit is the admission boundary. The same gate covers its live effect;
        // detection/native commands cannot start the old settings in between.
        let services = if plan.requested.is_some() { self.services_locked(false) }
            else { self.services.get().map(|result|result.as_ref().map_err(Clone::clone))
                .unwrap_or_else(||Err("Companion listener is disabled.".into())) };
        let mut listener = match services {
            Ok(services) => {
                if let Some(config) = &plan.requested {
                    // Initialization can read newer data from another process;
                    // only the typed, approved request supplies this live effect.
                    if crate::companion_panels::ready(&services.hub).unwrap_or(false) {
                        if let Err(error) = services.server.start(config.clone()) {
                            services.server.record_error(format!("Saved companion listener could not start: {error}"));
                        }
                    }
                }
                else { services.server.stop(); }
                self.notify_listener(Ok(services));
                serde_json::to_value(services.server.status()).unwrap_or_else(|_|json!({"enabled":false}))
            }
            Err(error) => {
                let error = plan.requested.is_some().then_some(error.as_str());
                self.notify_saved_listener_without_transport(revision, error);
                json!({"enabled":false,"lastError":error})
            }
        };
        listener["settingsRevision"] = json!(revision);
        listener["configuredEnabled"] = json!(plan.requested.is_some());
        listener["config"] = json!(plan.requested);
        self.detection.wake.notify();
        Ok(listener)
    }

    pub(super) fn listener_change_native(&self, request: &Value) -> Result<Value, String> {
        let mut request = request.clone();
        if request.get("companion").is_none() { request["companion"] = json!({}); }
        let plan = self.listener_plan(&request, false)?;
        let listener = self.listener_change_admitted(&plan, ||Ok(()))?;
        let mut status = self.inventory(false).unwrap_or_else(|error|json!({"statusError":error}));
        status["listener"] = listener;
        Ok(status)
    }
}

#[cfg(test)]
#[path="tests/listener_approval.rs"]
mod tests;
