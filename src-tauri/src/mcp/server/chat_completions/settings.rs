//! A provider's destination and key share one native protected SQLite record.
use super::{probe, valid_provider_key, validate_provider_binding, Probe};
use crate::mcp::Server;
use osg_companion_service::persistence::{self, NativeSealer};
use osg_persistence::{Change, Database};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Arc};
use tauri::Emitter;
use zeroize::{Zeroize, Zeroizing};

const DOMAIN: &str = "secrets";
const KEY: &str = "assistant-chat-completions";
const MAX_RECORD_BYTES: usize = 16 * 1024;
const CONFLICT: &str = "API connection changed. Reload before saving.";
const UNAVAILABLE: &str = "Protected API connection storage is unavailable.";

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Provider {
    pub endpoint: String,
    pub model: String,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    pub revision: u64,
    pub provider: Option<Provider>,
    #[serde(skip_serializing_if = "is_false")]
    pub unavailable: bool,
}

fn is_false(value: &bool) -> bool {
    !value
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Update {
    pub expected_revision: u64,
    pub endpoint: String,
    pub model: String,
    pub api_key: String,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Protected {
    endpoint: String,
    model: String,
    api_key: String,
}

impl Drop for Protected {
    fn drop(&mut self) {
        self.api_key.zeroize();
    }
}

impl Protected {
    fn provider(&self) -> Provider {
        Provider {
            endpoint: self.endpoint.clone(),
            model: self.model.clone(),
        }
    }

    fn validate(&self) -> Result<(), String> {
        validate_provider_binding(&self.endpoint, &self.model)?;
        if !valid_provider_key(&self.api_key) {
            return Err("Enter a valid endpoint, model, and API key.".into());
        }
        Ok(())
    }
}

struct PlatformSealer;
impl NativeSealer for PlatformSealer {
    fn available(&self) -> Result<(), String> {
        persistence::available()
    }
    fn seal(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        persistence::seal(bytes)
    }
    fn unseal(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        persistence::unseal(bytes)
    }
}

pub(in crate::mcp) struct Store {
    database: Result<Database, String>,
    sealer: Arc<dyn NativeSealer>,
}

impl Store {
    pub(in crate::mcp) fn open(path: Option<&Path>) -> Self {
        Self {
            database: path
                .ok_or_else(|| UNAVAILABLE.to_owned())
                .and_then(Database::for_namespace),
            sealer: Arc::new(PlatformSealer),
        }
    }

    fn database(&self) -> Result<&Database, String> {
        self.database.as_ref().map_err(Clone::clone)
    }

    fn load(&self) -> Result<(u64, Option<Protected>), String> {
        let (revision, record) = self.database()?.read_with_revision(DOMAIN, KEY)?;
        let record = record
            .map(|record| self.decode(&record.payload))
            .transpose()?;
        Ok((revision, record))
    }

    fn decode(&self, ciphertext: &[u8]) -> Result<Protected, String> {
        if ciphertext.len() > MAX_RECORD_BYTES {
            return Err(UNAVAILABLE.to_owned());
        }
        let bytes = Zeroizing::new(self.sealer.unseal(ciphertext).map_err(|_| UNAVAILABLE)?);
        if bytes.len() > MAX_RECORD_BYTES {
            return Err(UNAVAILABLE.to_owned());
        }
        let protected: Protected = serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
        protected.validate().map_err(|_| UNAVAILABLE)?;
        Ok(protected)
    }

    fn read(&self) -> Result<Snapshot, String> {
        let (revision, record) = self.database()?.read_with_revision(DOMAIN, KEY)?;
        match record
            .map(|record| self.decode(&record.payload))
            .transpose()
        {
            Ok(record) => Ok(Snapshot {
                revision,
                provider: record.as_ref().map(Protected::provider),
                unavailable: false,
            }),
            Err(_) => Ok(Snapshot {
                revision,
                provider: None,
                unavailable: true,
            }),
        }
    }

    #[cfg(test)]
    fn save(&self, expected_revision: u64, record: &Protected) -> Result<Snapshot, String> {
        self.save_admitted(expected_revision, record, || Ok(()))
    }

    fn save_admitted(
        &self,
        expected_revision: u64,
        record: &Protected,
        admit: impl FnOnce() -> Result<(), String>,
    ) -> Result<Snapshot, String> {
        let (revision, _old) = self.load()?;
        if revision != expected_revision {
            return Err(CONFLICT.into());
        }
        record.validate()?;
        self.sealer.available().map_err(|_| UNAVAILABLE)?;
        let plain = Zeroizing::new(serde_json::to_vec(record).map_err(|_| UNAVAILABLE)?);
        let encrypted = self.sealer.seal(&plain).map_err(|_| UNAVAILABLE)?;
        if encrypted.len() > MAX_RECORD_BYTES {
            return Err(UNAVAILABLE.into());
        }
        let revision = self.database()?.commit_admitted(
            &[Change {
                domain: DOMAIN,
                key: KEY,
                expected_revision,
                payload: Some(&encrypted),
            }],
            &[],
            &[],
            admit,
        )?[0];
        Ok(Snapshot {
            revision,
            provider: Some(record.provider()),
            unavailable: false,
        })
    }

    #[cfg(test)]
    fn remove(&self, expected_revision: u64) -> Result<Snapshot, String> {
        self.remove_admitted(expected_revision, || Ok(()))
    }

    fn remove_admitted(
        &self,
        expected_revision: u64,
        admit: impl FnOnce() -> Result<(), String>,
    ) -> Result<Snapshot, String> {
        // Explicit removal can discard a damaged opaque record without decrypting it.
        let (revision, record) = self.database()?.read_with_revision(DOMAIN, KEY)?;
        if revision != expected_revision {
            return Err(CONFLICT.into());
        }
        if record.is_none() {
            return Ok(Snapshot {
                revision,
                provider: None,
                unavailable: false,
            });
        }
        let revision = self.database()?.commit_admitted(
            &[Change {
                domain: DOMAIN,
                key: KEY,
                expected_revision,
                payload: None,
            }],
            &[],
            &[],
            admit,
        )?[0];
        Ok(Snapshot {
            revision,
            provider: None,
            unavailable: false,
        })
    }
}

impl Server {
    pub(in crate::mcp) fn api_turn_connection(
        &self,
        expected_revision: u64,
    ) -> Result<(String, Arc<super::Connection>), String> {
        let (revision, record) = self
            .chat_completions_settings
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .load()?;
        if revision != expected_revision {
            return Err(CONFLICT.into());
        }
        let mut record = record.ok_or("Save an API connection first.")?;
        let connection =
            super::Connection::new(&record.endpoint, std::mem::take(&mut record.api_key))?;
        Ok((std::mem::take(&mut record.model), Arc::new(connection)))
    }

    pub(crate) fn chat_completions_settings(&self) -> Result<Snapshot, String> {
        self.chat_completions_settings
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .read()
    }

    pub(crate) fn save_chat_completions_settings<Guard>(
        &self,
        update: Update,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Snapshot, String> {
        self.save_chat_completions_settings_before(update, None, || Ok(()), authorize)
    }

    pub(in crate::mcp) fn save_chat_completions_settings_before<Guard>(
        &self,
        update: Update,
        expires: Option<std::time::Instant>,
        before_probe: impl FnOnce() -> Result<(), String>,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Snapshot, String> {
        let candidate = Protected {
            endpoint: update.endpoint.trim().into(),
            model: update.model.trim().into(),
            api_key: update.api_key,
        };
        candidate.validate()?;
        let _probe = super::PROBE_SLOT
            .try_acquire()
            .map_err(|_| "An API connection test is already running.")?;
        let current = self.chat_completions_settings()?;
        if current.unavailable {
            return Err(UNAVAILABLE.into());
        }
        if current.revision != update.expected_revision {
            return Err(CONFLICT.into());
        }
        before_probe()?;
        probe(&candidate.endpoint, &candidate.model, &candidate.api_key)?;
        let _selection = self.lock_assistant_selection()?;
        let store = self
            .chat_completions_settings
            .lock()
            .map_err(|_| UNAVAILABLE)?;
        let saved = {
            let _authority = authorize()?;
            let _admission = self.manager.mcp_settings_admission()?;
            store.save_admitted(update.expected_revision, &candidate, || {
                Self::check_admin_deadline(expires)
            })?
        };
        self.retire_desktop_provider(Some(super::super::RunProvider::ApiKey));
        self.api_connection_changed(saved.revision);
        Ok(saved)
    }

    pub(crate) fn remove_chat_completions_settings<Guard>(
        &self,
        expected_revision: u64,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Snapshot, String> {
        self.remove_chat_completions_settings_before(expected_revision, None, authorize)
    }

    pub(in crate::mcp) fn remove_chat_completions_settings_before<Guard>(
        &self,
        expected_revision: u64,
        expires: Option<std::time::Instant>,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Snapshot, String> {
        let _permit = super::PROBE_SLOT
            .try_acquire()
            .map_err(|_| "An API connection test is already running.")?;
        let _selection = self.lock_assistant_selection()?;
        let store = self
            .chat_completions_settings
            .lock()
            .map_err(|_| UNAVAILABLE)?;
        let saved = {
            let _authority = authorize()?;
            let _admission = self.manager.mcp_settings_admission()?;
            store.remove_admitted(expected_revision, || Self::check_admin_deadline(expires))?
        };
        self.retire_desktop_provider(Some(super::super::RunProvider::ApiKey));
        self.api_connection_changed(saved.revision);
        Ok(saved)
    }

    pub(crate) fn probe_saved_chat_completions<Guard>(
        &self,
        expected_revision: u64,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Probe, String> {
        let _permit = super::PROBE_SLOT
            .try_acquire()
            .map_err(|_| "An API connection test is already running.")?;
        let (revision, record) = self
            .chat_completions_settings
            .lock()
            .map_err(|_| UNAVAILABLE)?
            .load()?;
        if revision != expected_revision {
            return Err(CONFLICT.into());
        }
        let record = record.ok_or("Save an API connection first.")?;
        {
            let _authority = authorize()?;
            let _admission = self.manager.mcp_settings_admission()?;
        }
        let result = probe(&record.endpoint, &record.model, &record.api_key)?;
        if self.chat_completions_settings()?.revision != revision {
            return Err(CONFLICT.into());
        }
        Ok(result)
    }

    pub(in crate::mcp) fn probe_draft_chat_completions<Guard>(
        &self,
        expected_revision: u64,
        endpoint: &str,
        model: &str,
        key: &str,
        authorize: impl Fn() -> Result<Guard, String>,
    ) -> Result<Probe, String> {
        let _permit = super::PROBE_SLOT
            .try_acquire()
            .map_err(|_| "An API connection test is already running.")?;
        let verify_revision = || {
            if self.chat_completions_settings()?.revision != expected_revision {
                return Err("API connection changed. Reload before testing.".to_owned());
            }
            Ok(())
        };
        let verify_authority = || {
            let _authority = authorize()?;
            let _admission = self.manager.mcp_settings_admission()?;
            Ok::<_, String>(())
        };
        validate_provider_binding(endpoint, model)?;
        verify_revision()?;
        verify_authority()?;
        let result = probe(endpoint, model, key);
        verify_revision()?;
        verify_authority()?;
        result
    }

    fn api_connection_changed(&self, revision: u64) {
        if let Some(app) = self
            .approval_window
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            let _ = app.emit_to(
                "main",
                "assistant-chat-completions-settings-changed",
                revision,
            );
        }
    }
}

#[tauri::command]
pub async fn mcp_chat_completions_settings_get(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Snapshot, String> {
    super::super::ollama::require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.chat_completions_settings())
        .await
        .map_err(|_| "The API connection settings worker stopped.")?
}

#[tauri::command]
pub async fn mcp_chat_completions_settings_save(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    expected_revision: u64,
    endpoint: String,
    model: String,
    api_key: String,
) -> Result<Snapshot, String> {
    super::super::ollama::require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.save_chat_completions_settings(
            Update {
                expected_revision,
                endpoint,
                model,
                api_key,
            },
            || Ok(()),
        )
    })
    .await
    .map_err(|_| "The API connection settings worker stopped.")?
}

#[tauri::command]
pub async fn mcp_chat_completions_settings_remove(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    expected_revision: u64,
) -> Result<Snapshot, String> {
    super::super::ollama::require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.remove_chat_completions_settings(expected_revision, || Ok(()))
    })
    .await
    .map_err(|_| "The API connection settings worker stopped.")?
}

#[tauri::command]
pub async fn mcp_chat_completions_settings_probe(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    expected_revision: u64,
) -> Result<Probe, String> {
    super::super::ollama::require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.probe_saved_chat_completions(expected_revision, || Ok(()))
    })
    .await
    .map_err(|_| "The API connection test worker stopped.")?
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
