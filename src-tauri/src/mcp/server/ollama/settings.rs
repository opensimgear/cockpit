use super::{require_local, valid_model, Arc, AssistantRun, Server};
use osg_persistence::{Database, Repository};
use serde::{Deserialize, Serialize};
use std::path::Path;
use tauri::Emitter;
use uuid::Uuid;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Connection {
    pub enabled: bool,
    pub port: u16,
    pub model: String,
}

impl Default for Connection {
    fn default() -> Self {
        Self {
            enabled: false,
            port: 11434,
            model: String::new(),
        }
    }
}

fn validate(settings: &Connection) -> Result<(), String> {
    if settings.port < 1024
        || settings.model.trim() != settings.model
        || (!settings.model.is_empty() && !valid_model(&settings.model))
        || (settings.enabled && settings.model.is_empty())
    {
        return Err("Choose a valid local Ollama port and model.".into());
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Update {
    pub expected_revision: u64,
    pub enabled: bool,
    pub port: u16,
    pub model: String,
}

#[derive(Clone, Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    pub revision: u64,
    pub settings: Connection,
}

pub(in crate::mcp) struct Store {
    repository: Option<Result<Repository<Connection>, String>>,
    snapshot: Snapshot,
}

impl Store {
    pub(in crate::mcp) fn open(path: Option<&Path>) -> Self {
        let repository = path.map(|path| {
            Repository::new(
                Database::for_namespace(path)?,
                "security",
                "assistant-ollama",
                1024,
                validate,
            )
        });
        Self {
            repository,
            snapshot: Snapshot::default(),
        }
    }

    fn read(&mut self) -> Result<Snapshot, String> {
        if let Some(repository) = &self.repository {
            let (revision, connection) =
                repository.as_ref().map_err(Clone::clone)?.load_snapshot()?;
            self.snapshot = Snapshot {
                revision,
                settings: connection.unwrap_or_default(),
            };
        }
        Ok(self.snapshot.clone())
    }

    fn save(&mut self, settings: Connection) -> Result<Snapshot, String> {
        validate(&settings)?;
        let revision = self
            .snapshot
            .revision
            .checked_add(1)
            .filter(|value| *value <= 9_007_199_254_740_991)
            .ok_or("Assistant settings revision exhausted.")?;
        if let Some(repository) = &self.repository {
            repository.as_ref().map_err(Clone::clone)?.save(&settings)?;
        }
        self.snapshot = Snapshot { revision, settings };
        Ok(self.snapshot.clone())
    }
}

impl Server {
    pub(crate) fn ollama_settings(&self) -> Result<Snapshot, String> {
        self.ollama_settings
            .lock()
            .map_err(|_| "Ollama settings are unavailable.")?
            .read()
    }

    pub(in crate::mcp) fn begin_saved_ollama(
        &self,
        request: Uuid,
        revision: u64,
    ) -> Result<(AssistantRun, Connection), String> {
        self.begin_owned_saved_ollama(request, revision, None)
    }

    pub(in crate::mcp) fn begin_owned_saved_ollama(
        &self,
        request: Uuid,
        revision: u64,
        owner: Option<crate::mcp::Principal>,
    ) -> Result<(AssistantRun, Connection), String> {
        let mut store = self
            .ollama_settings
            .lock()
            .map_err(|_| "Ollama settings are unavailable.")?;
        let snapshot = store.read()?;
        if snapshot.revision != revision || !snapshot.settings.enabled {
            return Err("Enable the local assistant and refresh its saved settings first.".into());
        }
        let run = self.begin_owned_ollama_generation(request, revision, super::RunProvider::Embedded, owner)?;
        Ok((run, snapshot.settings))
    }

    pub(crate) fn save_ollama_settings<Guard>(
        &self,
        update: Update,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Snapshot, String> {
        let _selection = self.lock_assistant_selection()?;
        let mut store = self
            .ollama_settings
            .lock()
            .map_err(|_| "Ollama settings are unavailable.")?;
        let current = store.read()?;
        if current.revision != update.expected_revision {
            return Err("Ollama settings changed. Reload before saving.".into());
        }
        let candidate = Connection {
            enabled: update.enabled,
            port: update.port,
            model: update.model.trim().into(),
        };
        validate(&candidate)?;
        if candidate.enabled && current.settings != candidate {
            self.require_ollama_probe(candidate.port, &candidate.model)?;
        }
        let saved = {
            // Take authorization and restore admission before starting a SQLite writer.
            let _authority = authorize()?;
            let _admission = self.manager.mcp_settings_admission()?;
            if current.settings == candidate {
                return Ok(current);
            }
            store.save(candidate)?
        };
        self.retire_desktop_provider(Some(super::RunProvider::Embedded));
        drop(store);
        let app = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(app) = app {
            let _ = app.emit_to("main", "assistant-ollama-settings-changed", saved.revision);
        }
        Ok(saved)
    }
}

#[tauri::command]
pub async fn mcp_ollama_settings_get(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Snapshot, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.ollama_settings())
        .await
        .map_err(|_| "The Ollama settings worker stopped.")?
}

#[tauri::command]
pub async fn mcp_ollama_settings_save(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    settings: Update,
) -> Result<Snapshot, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.save_ollama_settings(settings, || Ok(())))
        .await
        .map_err(|_| "The Ollama settings worker stopped.")?
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
