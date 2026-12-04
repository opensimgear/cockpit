use super::*;
use osg_streams::{Publisher, TopicSpec};

const TOPIC: &str = "settings.mcp";

pub(super) struct Observation {
    publisher: Publisher,
    previous: Value,
}

impl Server {
    pub(super) fn observe_settings(&self) -> Result<(), String> {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        let runtime = &self.manager.observations;
        let status = state.desktop_status();
        let publisher = runtime
            .broker()
            .register(
                TopicSpec {
                    topic: TOPIC.into(),
                    source: "mcp-settings".into(),
                    audiences: vec!["ui".into()],
                },
                status.clone(),
                runtime.captured_us(),
                TOPIC.into(),
            )
            .map_err(|error| error.to_string())?;
        state.observation = Some(Observation {
            publisher,
            previous: status,
        });
        Ok(())
    }

    pub(super) fn publish_settings(&self, state: &mut State) {
        let status = state.desktop_status();
        if let Some(observation) = state.observation.as_mut() {
            if observation.previous == status {
                return;
            }
            // This UI-only projection selects public credential metadata and
            // the pending token's ID, never its hash or one-time bearer token.
            if observation
                .publisher
                .publish_latest_state(1, status.clone(), self.manager.observations.captured_us(), TOPIC)
                .is_ok()
            {
                observation.previous = status;
            }
        }
    }
}

impl State {
    pub(super) fn desktop_status(&self) -> Value {
        let mut status = self.status();
        if !self.closed && self.store.error.is_none() {
            if let Some(token) = &self.approved_token {
                status["approvedTokenId"] = json!(token.credential.id);
            }
        }
        status
    }
    pub(super) fn status(&self) -> Value {
        let settings = &self.store.settings;
        json!({"settingsRevision":self.store.revision,"enabled":settings.enabled,"port":settings.port,
            "endpoint":format!("http://127.0.0.1:{}/mcp",settings.port),"running":self.listener.is_some(),
            "error":self.error,"credentials":settings.credentials.iter().map(Credential::metadata).collect::<Vec<_>>(),
            "protocolVersions":VERSIONS,"sdk":"rmcp 3.6.0","readOnly":self.store.error.is_some()})
    }
}

impl Server {
    /// Trusted native UI attaches reconcile external storage once before the
    /// broker captures its baseline. No IPC read or recurring watcher is needed.
    pub(crate) fn prepare_settings_observation(&self) {
        self.desktop_status();
    }

    pub(super) fn desktop_status(&self) -> Value {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let _ = self.refresh_credentials(&mut state);
        let status = state.desktop_status();
        self.publish_settings(&mut state);
        status
    }
}

#[cfg(test)]
#[path = "settings_observation_tests.rs"]
mod tests;
