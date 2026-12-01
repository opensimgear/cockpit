//! Local MCP transport. All tools share the desktop's existing native manager.
use crate::{
    gateways::GatewayManager,
    mcp_credentials::{Credential, Store},
    mcp_tools::{self, Tools},
};
use axum::{
    extract::{Request, State as AxumState},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use rmcp::{
    model::*,
    service::RequestContext,
    transport::streamable_http_server::{
        session::local::LocalSessionManager, StreamableHttpServerConfig, StreamableHttpService,
    },
    ErrorData, RoleServer, ServerHandler,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    borrow::Cow,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Semaphore;
use tokio_util::sync::CancellationToken;

mod caller;
pub(crate) mod assistant_selection;
pub(crate) mod chat_completions;
pub(crate) mod chatgpt_auth;
mod execution;
mod external_turns;
pub(crate) mod managed_acp;
pub(crate) mod ollama;
pub(crate) mod provider;
mod provider_http;
mod settings_observation;
#[cfg(test)]
mod controller_reassignment_tests;
#[cfg(test)]
mod device_history_tests;
#[cfg(test)]
mod gateway_history_tests;
#[cfg(test)]
mod gateway_module_forget_tests;
#[cfg(test)]
mod controller_lifecycle_tests;
#[cfg(test)]
mod standalone_action_tests;
use caller::Caller;
pub(crate) use caller::{AssistantRun, RunProvider};

const BODY_LIMIT: usize = 2_097_152;
// SDK structured results also include a text representation for older clients.
const RESPONSE_LIMIT: usize = 4_194_304;
const MAX_PROVIDER_EXCHANGES: usize = 4;
pub const VERSIONS: [&str; 2] = ["2025-11-25", "2026-07-28"];

#[derive(Clone, PartialEq, Eq)]
struct Principal {
    credential_hash:String,
    id: String,
    scope: String,
    generation: u64,
}
#[derive(Clone)]
struct AuthState {
    server: Arc<Server>,
    generation: u64,
}
struct Listener {
    cancellation: CancellationToken,
    port: u16,
    generation: u64,
}
struct State {
    store: Store,
    listener: Option<Listener>,
    generation: u64,
    error: Option<String>,
    closed: bool,
    observation: Option<settings_observation::Observation>,
    approved_token: Option<credentials::ApprovedToken>,
    assistant_run: Option<AssistantRun>,
}
pub struct Server {
    state: Mutex<State>,
    controls: Mutex<()>,
    assistant_control: Mutex<()>,
    assistant_selection: Mutex<assistant_selection::Store>,
    ollama: Mutex<Option<ollama::Turn>>,
    ollama_approval_runs: Mutex<std::collections::VecDeque<(uuid::Uuid, AssistantRun)>>,
    cancelled_ollama_requests: Mutex<std::collections::VecDeque<uuid::Uuid>>,
    ollama_readiness: Mutex<Option<ollama::readiness::Verified>>,
    ollama_settings: Mutex<ollama::settings::Store>,
    chat_completions_settings: Mutex<chat_completions::settings::Store>,
    manager: Arc<GatewayManager>,
    tools: Arc<Tools>,
    calls: Arc<Semaphore>,
    urgent: Arc<Semaphore>,
    provider_exchanges: Arc<Semaphore>,
    external_turns: Mutex<external_turns::Turns>,
    subscriptions: Semaphore,
    approval_window: Mutex<Option<tauri::AppHandle>>,
    approval_review: Mutex<Option<approval_review::Review>>,
    approval_lifecycle: RwLock<()>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsUpdate {
    pub(crate) expected_settings_revision:u64,
    pub(crate) enabled: bool,
    pub(crate) port: u16,
}

impl Server {
    pub fn native(manager: Arc<GatewayManager>) -> Arc<Self> {
        Self::open(
            manager,
            Some(crate::config_paths::config_path().with_file_name("mcp-v1.json")),
        )
    }
    pub(crate) fn open(manager: Arc<GatewayManager>, path: Option<PathBuf>) -> Arc<Self> {
        let store = Store::open(path.clone());
        let initial = SettingsUpdate {
            expected_settings_revision:store.revision,
            enabled: store.settings.enabled,
            port: store.settings.port,
        };
        let mut tools = Tools::new(manager.clone());
        if let Some(path) = path.as_deref() {
            let clients = store.error.is_none().then(|| store.settings.credentials.iter()
                .map(|credential| format!("mcp-{}", credential.id)).collect::<Vec<_>>());
            tools.enable_durable_approvals(path, clients.as_deref());
        }
        let server = Arc::new(Self {
            state: Mutex::new(State {
                error: store.error.clone(),
                store,
                listener: None,
                generation: 0,
                closed: false,
                observation: None,
                approved_token: None,
                assistant_run: None,
            }),
            controls: Mutex::new(()),
            assistant_control: Mutex::new(()),
            assistant_selection: Mutex::new(assistant_selection::Store::open(path.as_deref())),
            ollama: Mutex::new(None),
            ollama_approval_runs: Mutex::new(std::collections::VecDeque::new()),
            cancelled_ollama_requests: Mutex::new(std::collections::VecDeque::new()),
            ollama_readiness: Mutex::new(None),
            ollama_settings: Mutex::new(ollama::settings::Store::open(path.as_deref())),
            chat_completions_settings: Mutex::new(chat_completions::settings::Store::open(path.as_deref())),
            tools: Arc::new(tools),
            manager,
            calls: Arc::new(Semaphore::new(12)),
            urgent: Arc::new(Semaphore::new(4)),
            provider_exchanges: Arc::new(Semaphore::new(MAX_PROVIDER_EXCHANGES)),
            external_turns: Mutex::default(),
            subscriptions: Semaphore::new(8),
            approval_window: Mutex::new(None),
            approval_review: Mutex::new(None),
            approval_lifecycle: RwLock::new(()),
        });
        server.tools.bind_integration(Arc::downgrade(&server));
        server.manager.bind_mcp_restore_server(Arc::downgrade(&server));
        if let Err(error) = server.observe_settings() { eprintln!("Cannot start MCP settings observation: {error}"); }
        if initial.enabled {
            let _ = server.configure(initial);
        }
        server
    }
    pub fn status(&self) -> Value {
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        let _=self.refresh_credentials(&mut state);
        let status = state.status();
        self.publish_settings(&mut state);
        status
    }
    pub fn configure(self: &Arc<Self>, update: SettingsUpdate) -> Result<Value, String> {
        self.configure_with_approval(update, None)
    }
    fn configure_approved(
        self: &Arc<Self>,
        update: SettingsUpdate,
        caller: &Caller,
        expires: std::time::Instant,
    ) -> Result<Value, String> {
        self.configure_with_approval(update, Some((caller, expires)))
    }
    fn configure_with_approval(
        self: &Arc<Self>,
        update: SettingsUpdate,
        approval: Option<(&Caller, std::time::Instant)>,
    ) -> Result<Value, String> {
        let _activity_guard = self.manager.activity_mutation();
        let before = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            let _ = self.refresh_credentials(&mut state);
            json!({"enabled":state.store.settings.enabled,"port":state.store.settings.port})
        };
        let after = json!({"enabled":update.enabled,"port":update.port});
        let result = self.configure_inner(update, approval);
        let actual_after = if result.is_ok() { after } else { before.clone() };
        self.manager.record_external_change(
            "mcp_settings_update",
            None,
            None,
            &before,
            &actual_after,
            result.as_ref().err().map(String::as_str),
            "mcp",
        );
        result
    }
    fn configure_inner(
        self: &Arc<Self>,
        update: SettingsUpdate,
        approval: Option<(&Caller, std::time::Instant)>,
    ) -> Result<Value, String> {
        let _control = self.controls.lock().unwrap_or_else(|p| p.into_inner());
        if update.port < 1024 {
            return Err("Choose a TCP port between 1024 and 65535.".into());
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if state.closed {
            return Err("Cockpit is shutting down.".into());
        }
        self.refresh_credentials(&mut state)?;
        self.check_admin_approval(&state, approval)?;
        state.store.check_revision(update.expected_settings_revision)?;
        let unchanged = update.enabled
            && state
                .listener
                .as_ref()
                .is_some_and(|l| l.port == update.port);
        let socket = if update.enabled && !unchanged {
            match std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, update.port)) {
                Ok(socket) => {
                    socket.set_nonblocking(true).map_err(|e| e.to_string())?;
                    Some(socket)
                }
                Err(error) => {
                    let message = format!(
                        "Cannot start the local MCP server on port {}: {error}",
                        update.port
                    );
                    state.error = Some(message.clone());
                    self.publish_settings(&mut state);
                    return Err(message);
                }
            }
        } else {
            None
        };
        let mut next = state.store.settings.clone();
        next.enabled = update.enabled;
        next.port = update.port;
        self.check_admin_approval(&state, approval)?;
        if next!=state.store.settings {
            self.save_settings(&mut state, next, approval)?;
        }
        if !unchanged && state.listener.is_some() {
            for credential in &state.store.settings.credentials {
                self.native_authorization(&credential.id, false);
            }
        }
        for credential in &state.store.settings.credentials {
            self.native_authorization(&credential.id, update.enabled);
        }
        state.error = None;
        if !unchanged {
            if let Some(old) = state.listener.take() {
                old.cancellation.cancel();
            }
            state.generation = state.generation.wrapping_add(1);
            if let Some(socket) = socket {
                let generation = state.generation;
                let cancellation = CancellationToken::new();
                state.listener = Some(Listener {
                    cancellation: cancellation.clone(),
                    port: update.port,
                    generation,
                });
                let server = self.clone();
                tauri::async_runtime::spawn(async move {
                    server
                        .listen(socket, update.port, generation, cancellation)
                        .await;
                });
            }
        }
        drop(state);
        Ok(self.status())
    }
    pub fn shutdown(&self) {
        self.approval_window.lock().unwrap_or_else(|p| p.into_inner()).take();
        self.approval_review.lock().unwrap_or_else(|p| p.into_inner()).take();
        let assistant = self.assistant_control.lock().unwrap_or_else(|p| p.into_inner());
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.closed = true;
        state.approved_token = None;
        let run = state.assistant_run.take();
        for credential in &state.store.settings.credentials {
            self.native_authorization(&credential.id, false);
        }
        if let Some(listener) = state.listener.take() {
            listener.cancellation.cancel();
        }
        drop(state);
        if let Some(run) = run {
            self.retire_run(run, false);
        }
        drop(assistant);
        // Desktop shutdown stops Activity after this returns. Drain callbacks
        // that may still be recording the outcome of a native commit.
        let _drained = self.approval_lifecycle.write().unwrap_or_else(|p| p.into_inner());
    }

}

#[tauri::command]
pub async fn mcp_settings_get(state: tauri::State<'_, Arc<Server>>) -> Result<Value,String> {
    let server=state.inner().clone();
    tauri::async_runtime::spawn_blocking(move||server.desktop_status()).await.map_err(|_|"MCP settings worker failed.".into())
}
#[tauri::command]
pub async fn mcp_settings_update(
    settings: SettingsUpdate,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Value, String> {
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.configure(settings))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn mcp_credential_create(
    name: String,
    scope: String,
    expected_settings_revision:u64,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Value, String> {
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.create_credential(name, scope,expected_settings_revision))
        .await
        .map_err(|e| e.to_string())?
}
#[tauri::command]
pub async fn mcp_credential_revoke(
    id: String,
    expected_settings_revision:u64,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Value, String> {
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.revoke_credential(&id,expected_settings_revision))
        .await
        .map_err(|e| e.to_string())?
}


#[tauri::command]
pub async fn mcp_credential_rotate(id:String,expected_settings_revision:u64,state:tauri::State<'_,Arc<Server>>)->Result<Value,String>{
    let server=state.inner().clone();
    tauri::async_runtime::spawn_blocking(move||server.rotate_credential(&id,expected_settings_revision)).await.map_err(|_|"MCP credential worker failed.".to_owned())?
}

#[tauri::command]
pub async fn mcp_credential_take(id: String, state: tauri::State<'_, Arc<Server>>) -> Result<Value, String> {
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.take_approved_token(&id))
        .await.map_err(|_| "MCP credential worker failed.".to_owned())?
}

mod auth;
mod approval_dialog;
mod approval;
pub(crate) mod approval_review;
mod observation_uri;
mod credentials;
mod transport;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod ipc_tests;
#[cfg(test)]
mod transport_tests;
#[cfg(test)]
mod observation_stress_tests;
