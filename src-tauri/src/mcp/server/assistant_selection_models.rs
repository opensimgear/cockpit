use super::{managed_acp, Database, Path, Provider, Repository, Server, Snapshot, STALE};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const MAX_REVISION: u64 = 9_007_199_254_740_991;

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ModelSettings {
    pub(crate) chat_model: Option<String>,
    pub(crate) auto_model: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_choices_are_scoped_to_the_adapter_and_survive_reopening() {
        let directory = crate::test_directory();
        let path = directory.path().join("mcp.json");
        let choices = ModelSettings {
            chat_model: Some("claude-chat".into()),
            auto_model: Some("claude-auto".into()),
        };
        let mut store = ModelStore::open(Some(&path));
        assert_eq!(
            store.read(Provider::AcpClaude).unwrap(),
            (0, ModelSettings::default())
        );
        assert_eq!(store.save(Provider::AcpClaude, choices.clone()).unwrap(), 1);
        drop(store);
        let mut reopened = ModelStore::open(Some(&path));
        assert_eq!(
            reopened.read(Provider::AcpCodex).unwrap(),
            (1, ModelSettings::default())
        );
        assert_eq!(reopened.read(Provider::AcpClaude).unwrap(), (1, choices));
    }

    #[test]
    fn model_writes_require_current_revisions_authority_and_advertised_models() {
        use super::super::Arc;
        use crate::gateways::GatewayManager;

        let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
        assert!(server
            .save_desktop_assistant_models(0, 0, ModelSettings::default(), || Ok(()))
            .is_err());
        server
            .select_desktop_assistant(0, Provider::AcpClaude, || Ok(()))
            .unwrap();
        assert!(server
            .save_desktop_assistant_models(0, 0, ModelSettings::default(), || Ok(()))
            .is_err());
        assert!(server
            .save_desktop_assistant_models(1, 0, ModelSettings::default(), || Err::<(), _>(
                "revoked".into()
            ))
            .is_err());
        let explicit = ModelSettings {
            chat_model: Some("not-advertised".into()),
            auto_model: None,
        };
        assert!(server
            .save_desktop_assistant_models(1, 0, explicit.clone(), || Ok(()))
            .is_err());

        server
            .lock_assistant_selection()
            .unwrap()
            .models
            .save(Provider::AcpClaude, explicit)
            .unwrap();
        assert!(server
            .save_desktop_assistant_models(1, 0, ModelSettings::default(), || Ok(()))
            .is_err());
        let cleared = server
            .save_desktop_assistant_models(1, 1, ModelSettings::default(), || Ok(()))
            .unwrap();
        assert_eq!(cleared.model_revision, 2);
        assert_eq!(cleared.models, ModelSettings::default());
        server.shutdown();
    }
}

type Saved = BTreeMap<Provider, ModelSettings>;

pub(super) struct ModelStore {
    repository: Option<Result<Repository<Saved>, String>>,
    revision: u64,
    saved: Saved,
    catalogue: Option<(u64, u64, managed_acp::ModelCatalogue)>,
}

impl ModelStore {
    pub(super) fn open(path: Option<&Path>) -> Self {
        Self {
            repository: path.map(|path| {
                Repository::new(
                    Database::for_namespace(path)?,
                    "security",
                    "assistant-acp-models",
                    8192,
                    |_| Ok(()),
                )
            }),
            revision: 0,
            saved: Saved::new(),
            catalogue: None,
        }
    }

    pub(super) fn read(&mut self, provider: Provider) -> Result<(u64, ModelSettings), String> {
        if let Some(repository) = &self.repository {
            let (revision, saved) = repository.as_ref().map_err(Clone::clone)?.load_snapshot()?;
            self.revision = revision;
            self.saved = saved.unwrap_or_default();
        }
        Ok((
            self.revision,
            self.saved.get(&provider).cloned().unwrap_or_default(),
        ))
    }

    fn save(&mut self, provider: Provider, models: ModelSettings) -> Result<u64, String> {
        let revision = self
            .revision
            .checked_add(1)
            .filter(|revision| *revision <= MAX_REVISION)
            .ok_or("Assistant model revision exhausted.")?;
        let mut saved = self.saved.clone();
        saved.insert(provider, models);
        if let Some(repository) = &self.repository {
            repository.as_ref().map_err(Clone::clone)?.save(&saved)?;
        }
        self.saved = saved;
        self.revision = revision;
        Ok(revision)
    }

    fn accepts(&self, selection: u64, connection: u64, id: &str) -> bool {
        self.catalogue
            .as_ref()
            .is_some_and(|(current_selection, current_connection, catalogue)| {
                *current_selection == selection
                    && *current_connection == connection
                    && catalogue.can_switch
                    && catalogue.options.iter().any(|option| option.id == id)
            })
    }
}

impl Server {
    pub(crate) async fn desktop_assistant_models(
        &self,
        selection_revision: u64,
        connection_revision: u64,
    ) -> Result<managed_acp::ModelCatalogue, String> {
        let provider = {
            let mut store = self.lock_assistant_selection()?;
            let (revision, choice) = store.read()?;
            if revision != selection_revision {
                return Err(STALE.into());
            }
            choice
                .and_then(Provider::acp)
                .ok_or("Select an ACP provider first.")?
        };
        let _permit = self
            .provider_exchanges
            .try_acquire()
            .map_err(|_| "All ACP connections are in use. Try loading models again shortly.")?;
        let catalogue = managed_acp::discover_models(provider, connection_revision).await?;
        let mut store = self.lock_assistant_selection()?;
        if store.read()?.0 != selection_revision {
            return Err(STALE.into());
        }
        store.models.catalogue = Some((selection_revision, connection_revision, catalogue.clone()));
        Ok(catalogue)
    }

    pub(crate) fn save_desktop_assistant_models<Guard>(
        &self,
        selection_revision: u64,
        expected_model_revision: u64,
        models: ModelSettings,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Snapshot, String> {
        let mut store = self.lock_assistant_selection()?;
        let (revision, choice) = store.read()?;
        let provider = choice
            .filter(|choice| choice.acp().is_some())
            .ok_or("Select an ACP provider first.")?;
        let (model_revision, previous) = store.models.read(provider)?;
        if revision != selection_revision || model_revision != expected_model_revision {
            return Err(STALE.into());
        }
        let available = self.available_assistant_connections();
        let connection = available
            .connection(provider)
            .map_or(0, |connection| connection.0);
        let model_revision = {
            let _authority = authorize()?;
            let _restore = self.manager.mcp_settings_admission()?;
            if models == previous {
                return Ok(available.snapshot(revision, choice, model_revision, previous));
            }
            for (requested, saved) in [
                (&models.chat_model, &previous.chat_model),
                (&models.auto_model, &previous.auto_model),
            ] {
                if requested != saved
                    && requested
                        .as_ref()
                        .is_some_and(|id| !store.models.accepts(revision, connection, id))
                {
                    return Err(
                        "Load the adapter's model list and choose a model it advertises.".into(),
                    );
                }
            }
            store.models.save(provider, models.clone())?
        };
        drop(store);
        self.emit_assistant_settings_change(revision);
        Ok(available.snapshot(revision, choice, model_revision, models))
    }
}
