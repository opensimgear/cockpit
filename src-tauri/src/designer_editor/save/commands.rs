use super::*;

#[tauri::command]
pub(crate) async fn designer_editor_take_save(
    window: WebviewWindow,
    request_id: Uuid,
) -> Result<Option<SaveTask>, String> {
    require_main(&window)?;
    window
        .state::<crate::NativeGateway>()
        .0
        .take_designer_save(request_id)
}

#[tauri::command]
pub(crate) async fn designer_editor_save_workspace(
    window: WebviewWindow,
    request_id: Uuid,
    workspace: Value,
) -> Result<Value, String> {
    require_main(&window)?;
    let gateway = window.state::<crate::NativeGateway>().0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        gateway.commit_designer_save_workspace(request_id, workspace)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn designer_editor_save_companion(
    window: WebviewWindow,
    request_id: Uuid,
    command: String,
    companion: Value,
) -> Result<Value, String> {
    require_main(&window)?;
    let gateway = window.state::<crate::NativeGateway>().0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        gateway.designer_save_companion(request_id, command, companion)
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub(crate) async fn designer_editor_save_result(
    window: WebviewWindow,
    request_id: Uuid,
    result: Option<Value>,
    error: Option<String>,
) -> Result<bool, String> {
    require_main(&window)?;
    Ok(window
        .state::<crate::NativeGateway>()
        .0
        .designer_editor
        .finish_save(request_id, result, error))
}
