//! Desktop assistant provider selection and exact-generation turn admission.
use super::{
    ollama::{self, Answer, HistoryTurn, Progress, Transport},
    Arc, AssistantRun, RunProvider, Server,
};
use osg_persistence::{Database, Repository};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::MutexGuard};
use tauri::Emitter;
use uuid::Uuid;

const STALE: &str = "The assistant connection changed. Refresh its settings first.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Provider {
    #[default]
    Off,
    Ollama,
    ChatCompletions,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    selection_revision: u64,
    provider: Provider,
    connection_revision: u64,
    model: String,
    ready: bool,
    ollama_available: bool,
    api_available: bool,
}

impl Snapshot {
    pub(super) fn ready_for(&self, selection: u64, connection: u64) -> bool {
        self.ready && self.selection_revision == selection && self.connection_revision == connection
    }
}

pub(super) struct Store {
    repository: Option<Result<Repository<Provider>, String>>,
    selection: (u64, Option<Provider>),
}

impl Store {
    pub(super) fn open(path: Option<&Path>) -> Self {
        Self {
            repository: path.map(|path| {
                Repository::new(
                    Database::for_namespace(path)?,
                    "security",
                    "assistant-provider",
                    128,
                    |_| Ok(()),
                )
            }),
            selection: (0, None),
        }
    }

    fn read(&mut self) -> Result<(u64, Option<Provider>), String> {
        if let Some(repository) = &self.repository {
            self.selection = repository.as_ref().map_err(Clone::clone)?.load_snapshot()?;
        }
        Ok(self.selection)
    }

    fn save(&mut self, provider: Provider) -> Result<u64, String> {
        let revision = self
            .selection
            .0
            .checked_add(1)
            .filter(|value| *value <= 9_007_199_254_740_991)
            .ok_or("Assistant selection revision exhausted.")?;
        if let Some(repository) = &self.repository {
            repository.as_ref().map_err(Clone::clone)?.save(&provider)?;
        }
        self.selection = (revision, Some(provider));
        Ok(revision)
    }
}

struct Available {
    ollama: Option<(u64, String)>,
    api: Option<(u64, String)>,
}

impl Available {
    fn effective(&self, choice: Option<Provider>) -> Provider {
        choice.unwrap_or(if self.ollama.is_some() {
            Provider::Ollama
        } else {
            Provider::Off
        })
    }

    fn connection(&self, provider: Provider) -> Option<&(u64, String)> {
        match provider {
            Provider::Off => None,
            Provider::Ollama => self.ollama.as_ref(),
            Provider::ChatCompletions => self.api.as_ref(),
        }
    }

    fn snapshot(&self, selection_revision: u64, choice: Option<Provider>) -> Snapshot {
        let provider = self.effective(choice);
        let connection = self.connection(provider);
        let (connection_revision, model) = connection.cloned().unwrap_or_default();
        Snapshot {
            selection_revision,
            provider,
            connection_revision,
            model,
            ready: connection.is_some(),
            ollama_available: self.ollama.is_some(),
            api_available: self.api.is_some(),
        }
    }
}

impl Server {
    pub(super) fn lock_assistant_selection(&self) -> Result<MutexGuard<'_, Store>, String> {
        self.assistant_selection
            .lock()
            .map_err(|_| "Assistant selection is unavailable.".into())
    }

    pub(super) fn retire_desktop_provider(&self, provider: Option<RunProvider>) {
        let previous = {
            let mut active = self.ollama.lock().unwrap_or_else(|p| p.into_inner());
            if active
                .as_ref()
                .is_some_and(|turn| provider.is_none_or(|provider| turn.run.provider() == provider))
            {
                active.take()
            } else {
                None
            }
        };
        if let Some(previous) = previous {
            self.retire_assistant_run(&previous.run);
        }
    }

    fn available_assistant_connections(&self) -> Available {
        let ollama = self.ollama_settings().ok().and_then(|current| {
            current
                .settings
                .enabled
                .then_some((current.revision, current.settings.model))
        });
        let api = self.chat_completions_settings().ok().and_then(|current| {
            current
                .provider
                .map(|provider| (current.revision, provider.model))
        });
        Available { ollama, api }
    }

    pub(crate) fn desktop_assistant_settings(&self) -> Result<Snapshot, String> {
        let mut selection = self.lock_assistant_selection()?;
        let (revision, provider) = selection.read()?;
        Ok(self
            .available_assistant_connections()
            .snapshot(revision, provider))
    }

    pub(crate) fn select_desktop_assistant<Guard>(
        &self,
        expected_revision: u64,
        provider: Provider,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Snapshot, String> {
        let mut selection = self.lock_assistant_selection()?;
        let (revision, choice) = selection.read()?;
        if expected_revision != revision {
            return Err(STALE.into());
        }
        let available = self.available_assistant_connections();
        if provider != Provider::Off && available.connection(provider).is_none() {
            return Err("Configure and test that provider before selecting it.".into());
        }
        let saved_revision = {
            let _authority = authorize()?;
            let _restore = self.manager.mcp_settings_admission()?;
            if choice == Some(provider) {
                return Ok(available.snapshot(revision, choice));
            }
            selection.save(provider)?
        };
        self.retire_desktop_provider(None);
        drop(selection);
        let app = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(app) = app {
            let _ = app.emit_to("main", "assistant-selection-changed", saved_revision);
        }
        Ok(available.snapshot(saved_revision, Some(provider)))
    }

    pub(super) fn begin_implicit_ollama(
        &self,
        request: Uuid,
        connection_revision: u64,
    ) -> Result<(AssistantRun, ollama::settings::Connection), String> {
        let mut selection = self.lock_assistant_selection()?;
        if selection.read()?.1.is_some() {
            return Err(STALE.into());
        }
        self.begin_saved_ollama(request, connection_revision)
    }

    pub(super) fn begin_desktop_assistant(
        &self,
        request: Uuid,
        selection_revision: u64,
        connection_revision: u64,
    ) -> Result<(AssistantRun, Transport, String), String> {
        self.begin_selected_assistant(request, selection_revision, connection_revision, None)
    }

    pub(super) fn begin_selected_assistant(
        &self,
        request: Uuid,
        selection_revision: u64,
        connection_revision: u64,
        owner: Option<super::Principal>,
    ) -> Result<(AssistantRun, Transport, String), String> {
        let mut selection = self.lock_assistant_selection()?;
        let (revision, choice) = selection.read()?;
        if revision != selection_revision {
            return Err(STALE.into());
        }
        match choice {
            Some(Provider::Off) => Err("Enable the assistant first.".into()),
            Some(Provider::ChatCompletions) => {
                let (model, connection) = self.api_turn_connection(connection_revision)?;
                let run = self.begin_owned_ollama_generation(
                    request,
                    connection_revision,
                    RunProvider::ApiKey,
                    owner,
                )?;
                Ok((run, Transport::ChatCompletions(connection), model))
            }
            Some(Provider::Ollama) | None => {
                let (run, connection) =
                    self.begin_owned_saved_ollama(request, connection_revision, owner)?;
                Ok((run, Transport::Ollama(connection.port), connection.model))
            }
        }
    }
}

#[tauri::command]
pub async fn mcp_assistant_settings_get(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Snapshot, String> {
    ollama::require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.desktop_assistant_settings())
        .await
        .map_err(|_| "The assistant settings worker stopped.")?
}

#[tauri::command]
pub async fn mcp_assistant_settings_select(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    expected_revision: u64,
    provider: Provider,
) -> Result<Snapshot, String> {
    ollama::require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.select_desktop_assistant(expected_revision, provider, || Ok(()))
    })
    .await
    .map_err(|_| "The assistant settings worker stopped.")?
}

#[tauri::command]
pub async fn mcp_assistant_ask(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    request_id: Uuid,
    selection_revision: u64,
    expected_revision: u64,
    prompt: String,
    history: Option<Vec<HistoryTurn>>,
    progress: Option<tauri::ipc::JavaScriptChannelId>,
) -> Result<Answer, String> {
    ollama::require_local(&window)?;
    let channel: Option<tauri::ipc::Channel<Progress>> =
        progress.map(|id| id.channel_on(window.as_ref().clone()));
    let prompt = prompt.trim();
    ollama::validate_prompt(prompt)?;
    let history = history.unwrap_or_default();
    ollama::validate_history(&history)?;
    let server = state.inner().clone();
    let setup = server.clone();
    let (run, transport, model) = tauri::async_runtime::spawn_blocking(move || {
        setup.begin_desktop_assistant(request_id, selection_revision, expected_revision)
    })
    .await
    .map_err(|_| "The assistant settings worker stopped.")??;
    server
        .finish_assistant(
            run, request_id, transport, &model, prompt, &history,
            channel.map(super::ollama::ProgressSink::Desktop),
        )
        .await
}

#[cfg(test)]
#[path = "assistant_selection_tests.rs"]
mod tests;
