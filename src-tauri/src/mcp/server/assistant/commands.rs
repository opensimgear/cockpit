//! Native IPC for the built-in Assistant.
use super::super::assistant_selection::{ModelSettings, Provider, Snapshot};
use super::{
    approval_state, validate_history, validate_prompt, Answer, Arc, HistoryTurn, PageContext,
    PermissionMode, Progress, ProgressSink, Server, TurnOptions,
};
use tauri::Manager;
use uuid::Uuid;

#[tauri::command]
pub async fn mcp_assistant_settings_get(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
) -> Result<Snapshot, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.desktop_assistant_settings())
        .await
        .map_err(|_| "The assistant settings worker stopped.")?
}

#[tauri::command]
pub async fn mcp_assistant_models(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    selection_revision: u64,
    connection_revision: u64,
) -> Result<super::super::managed_acp::ModelCatalogue, String> {
    require_local(&window)?;
    state.desktop_assistant_models(selection_revision, connection_revision).await
}

#[tauri::command]
pub async fn mcp_assistant_models_save(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    selection_revision: u64,
    model_revision: u64,
    models: ModelSettings,
) -> Result<Snapshot, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.save_desktop_assistant_models(selection_revision, model_revision, models, || Ok(()))
    })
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
    require_local(&window)?;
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
    model_revision: Option<u64>,
    prompt: String,
    history: Option<Vec<HistoryTurn>>,
    progress: Option<tauri::ipc::JavaScriptChannelId>,
    permission_mode: Option<PermissionMode>,
    page_context: Option<PageContext>,
) -> Result<Answer, String> {
    require_local(&window)?;
    let channel: Option<tauri::ipc::Channel<Progress>> =
        progress.map(|id| id.channel_on(window.as_ref().clone()));
    let prompt = prompt.trim();
    validate_prompt(prompt)?;
    let history = history.unwrap_or_default();
    validate_history(&history)?;
    if let Some(context) = &page_context {
        context.validate()?;
    }
    let server = state.inner().clone();
    let setup = server.clone();
    let (run, provider, models) = tauri::async_runtime::spawn_blocking(move || {
        setup.begin_desktop_assistant(request_id, selection_revision, expected_revision, model_revision)
    })
    .await
    .map_err(|_| "The assistant settings worker stopped.")??;
    server
        .finish_assistant(
            run,
            request_id,
            provider,
            expected_revision,
            prompt,
            &history,
            channel.map(ProgressSink::Desktop),
            TurnOptions {
                permission_mode: permission_mode.unwrap_or_default(),
                page_context,
                models,
            },
        )
        .await
}

pub(in crate::mcp) fn require_local(window: &tauri::WebviewWindow) -> Result<(), String> {
    if window.label() == "main"
        && window.url().ok().is_some_and(|url| {
            crate::local_document(&url, window.app_handle().config().build.dev_url.as_ref())
        })
    {
        Ok(())
    } else {
        Err("Local assistant controls require the Cockpit window.".into())
    }
}

#[tauri::command]
pub async fn mcp_assistant_approval_state(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    request_ids: Vec<Uuid>,
    operations: Vec<approval_state::TrackedOperation>,
) -> Result<approval_state::ApprovalState, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        server.assistant_approval_state(&request_ids, &operations)
    })
    .await
    .map_err(|_| "Cockpit could not read local assistant approvals.".to_owned())?
}

#[tauri::command]
pub async fn mcp_assistant_stop(
    window: tauri::WebviewWindow,
    state: tauri::State<'_, Arc<Server>>,
    request_id: Uuid,
) -> Result<bool, String> {
    require_local(&window)?;
    let server = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || server.cancel_assistant(request_id))
        .await
        .map_err(|_| "Cockpit could not stop the local assistant.".into())
}
