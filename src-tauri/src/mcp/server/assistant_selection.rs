//! Desktop assistant provider selection and exact-generation turn admission.
use super::{
    managed_acp::{self, NativeProvider},
    Arc, AssistantRun, RunProvider, Server,
};
use osg_persistence::{Database, Repository};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::MutexGuard};
use tauri::Emitter;
use uuid::Uuid;
#[path = "assistant_selection_models.rs"]
mod models;
pub(crate) use models::ModelSettings;

const STALE: &str = "The assistant connection changed. Refresh its settings first.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Provider {
    #[default]
    Off,
    AcpClaude,
    AcpCodex,
    AcpGemini,
    AcpOpenCode,
    AcpPi,
}

impl Provider {
    const ACP: [Self; 5] = [
        Self::AcpClaude,
        Self::AcpCodex,
        Self::AcpGemini,
        Self::AcpOpenCode,
        Self::AcpPi,
    ];

    fn acp(self) -> Option<NativeProvider> {
        match self {
            Self::AcpClaude => Some(NativeProvider::Claude),
            Self::AcpCodex => Some(NativeProvider::Codex),
            Self::AcpGemini => Some(NativeProvider::Gemini),
            Self::AcpOpenCode => Some(NativeProvider::OpenCode),
            Self::AcpPi => Some(NativeProvider::Pi),
            _ => None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    selection_revision: u64,
    provider: Provider,
    connection_revision: u64,
    model: String,
    ready: bool,
    model_revision: u64,
    #[serde(flatten)]
    models: ModelSettings,
}

impl Snapshot {
    pub(super) fn ready_for(&self, selection: u64, connection: u64) -> bool {
        self.ready && self.selection_revision == selection && self.connection_revision == connection
    }
}

pub(super) struct Store {
    repository: Option<Result<Repository<Provider>, String>>,
    selection: (u64, Option<Provider>),
    models: models::ModelStore,
}

impl Store {
    pub(super) fn open(path: Option<&Path>) -> Self {
        Self {
            repository: path.map(|path| {
                Repository::new(
                    Database::for_namespace(path)?,
                    "security",
                    "assistant-acp-provider",
                    128,
                    |_| Ok(()),
                )
            }),
            selection: (0, None),
            models: models::ModelStore::open(path),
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
    connections: Vec<(Provider, (u64, String))>,
}

impl Available {
    fn connection(&self, provider: Provider) -> Option<&(u64, String)> {
        self.connections
            .iter()
            .find_map(|(available, connection)| (*available == provider).then_some(connection))
    }

    fn snapshot(&self, selection_revision: u64, choice: Option<Provider>, model_revision: u64, models: ModelSettings) -> Snapshot {
        let provider = choice.unwrap_or_default();
        let connection = self.connection(provider);
        let (connection_revision, model) = connection.cloned().unwrap_or_default();
        Snapshot {
            selection_revision,
            provider,
            connection_revision,
            model: models.chat_model.clone().unwrap_or(model),
            ready: connection.is_some(),
            model_revision,
            models,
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
            let mut active = self
                .assistant_turn
                .lock()
                .unwrap_or_else(|p| p.into_inner());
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
        Available {
            connections: Provider::ACP
                .into_iter()
                .filter_map(|provider| {
                    managed_acp::native_connection(provider.acp()?)
                        .map(|connection| (provider, connection))
                })
                .collect(),
        }
    }

    pub(crate) fn desktop_assistant_settings(&self) -> Result<Snapshot, String> {
        let mut selection = self.lock_assistant_selection()?;
        let (revision, provider) = selection.read()?;
        let (model_revision, models) = selection.models.read(provider.unwrap_or_default())?;
        Ok(self
            .available_assistant_connections()
            .snapshot(revision, provider, model_revision, models))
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
        let (model_revision, models) = selection.models.read(provider)?;
        let saved_revision = {
            let _authority = authorize()?;
            let _restore = self.manager.mcp_settings_admission()?;
            if choice == Some(provider) {
                return Ok(available.snapshot(revision, choice, model_revision, models));
            }
            selection.save(provider)?
        };
        self.retire_desktop_provider(None);
        drop(selection);
        self.emit_assistant_settings_change(saved_revision);
        Ok(available.snapshot(saved_revision, Some(provider), model_revision, models))
    }

    fn emit_assistant_settings_change(&self, revision: u64) {
        let app = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(app) = app {
            let _ = app.emit_to("main", "assistant-selection-changed", revision);
        }
    }

    pub(super) fn begin_desktop_assistant(
        &self,
        request: Uuid,
        selection_revision: u64,
        connection_revision: u64,
        model_revision: Option<u64>,
    ) -> Result<(AssistantRun, NativeProvider, ModelSettings), String> {
        self.begin_desktop_assistant_with(
            request,
            selection_revision,
            connection_revision,
            model_revision,
            managed_acp::native_connection,
        )
    }

    fn begin_desktop_assistant_with(
        &self,
        request: Uuid,
        selection_revision: u64,
        connection_revision: u64,
        model_revision: Option<u64>,
        connect: impl FnOnce(NativeProvider) -> Option<(u64, String)>,
    ) -> Result<(AssistantRun, NativeProvider, ModelSettings), String> {
        let mut selection = self.lock_assistant_selection()?;
        let (revision, choice) = selection.read()?;
        if revision != selection_revision {
            return Err(STALE.into());
        }
        let provider = choice.unwrap_or_default();
        let Some(acp) = provider.acp() else {
            return Err("Enable the assistant first.".into());
        };
        let (revision, _) =
            connect(acp).ok_or("Install and sign in to the selected ACP adapter first.")?;
        if revision != connection_revision {
            return Err(STALE.into());
        }
        let (current_model_revision, models) = selection.models.read(provider)?;
        if model_revision.is_some_and(|expected| expected != current_model_revision) {
            return Err(STALE.into());
        }
        let run = self.begin_assistant_generation(request, revision, RunProvider::ManagedAcp)?;
        Ok((run, acp, models))
    }
}

#[cfg(test)]
#[path = "assistant_selection_tests.rs"]
mod tests;
