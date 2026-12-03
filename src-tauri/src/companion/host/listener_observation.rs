use super::{Runtime, Services};
use crate::observations;
use osg_streams::{Publisher, TopicSpec};
use serde_json::{json, Value};

const TOPIC: &str = "companion.listener";

pub(super) struct Observation {
    publisher: Publisher,
    runtime: observations::Runtime,
    previous: Value,
}

impl Runtime {
    pub(crate) fn observe_listener(&self, runtime: &observations::Runtime) -> Result<(), String> {
        // Serialize registration with settings commits without initializing the
        // lazy transport, metadata, or namespace for a passive reader.
        let _listener = self.listener_gate.lock().unwrap_or_else(|p| p.into_inner());
        let mut observation = self.listener_observation.lock().unwrap_or_else(|p| p.into_inner());
        let payload = self.listener_inventory_payload();
        let publisher = runtime.broker().register(
            TopicSpec {
                topic: TOPIC.into(),
                source: "companion-listener".into(),
                audiences: vec!["ui".into(), "browser".into(), "mcp".into()],
            },
            payload.clone(), runtime.captured_us(), TOPIC.into(),
        ).map_err(|error| error.to_string())?;
        *observation = Some(Observation { publisher, runtime: runtime.clone(), previous: payload });
        Ok(())
    }

    pub(super) fn notify_listener(&self, services: Result<&Services, &str>) {
        let listener = match services {
            Ok(services) => {
                let (revision, config) = services.saved_listener.snapshot();
                let mut listener = json!(services.server.status());
                listener["settingsRevision"] = json!(revision);
                listener["configuredEnabled"] = json!(config.is_some());
                listener["config"] = json!(config);
                listener
            }
            Err(_) => self.listener_inventory_state().unwrap_or(Value::Null),
        };
        self.notify_saved_listener(listener);
    }

    pub(super) fn notify_saved_listener(&self, listener: Value) {
        let mut observation = self.listener_observation.lock().unwrap_or_else(|p| p.into_inner());
        let Some(observation) = observation.as_mut() else { return; };
        // Local interface freshness belongs to explicit focus refresh. Repeated
        // unchanged bind retries must not enumerate network interfaces.
        if observation.previous["listener"] == listener { return; }
        let payload = Self::listener_payload(listener);
        if observation.publisher.publish_latest_state(
            observation.publisher.generation(), payload.clone(), observation.runtime.captured_us(), TOPIC,
        ).is_ok() { observation.previous = payload; }
    }

    pub(super) fn refresh_listener_after_service_error(&self) {
        // Detection observes services() errors after its lifecycle guard drops.
        // Keep capture and publication together with any concurrent saved commit.
        let _listener = self.listener_gate.lock().unwrap_or_else(|p| p.into_inner());
        self.notify_listener(Err("service unavailable"));
    }

    fn listener_inventory_payload(&self) -> Value {
        Self::listener_payload(self.listener_inventory_state().unwrap_or(Value::Null))
    }

    fn listener_payload(listener: Value) -> Value {
        let interfaces = if listener.is_null() { Vec::new() } else { super::interface_addresses() };
        json!({"listener":listener,"interfaces":interfaces})
    }
}
