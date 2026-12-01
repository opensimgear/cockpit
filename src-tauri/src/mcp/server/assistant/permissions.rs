use super::{Arc, AssistantRun, Deserialize, Server, Value};
use tauri::Manager;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PermissionMode {
    #[default]
    Ask,
    Auto,
    Yolo,
}

pub(in crate::mcp) const AUTO_DESTRUCTIVE_NOTE: &str = "Auto flagged this action as potentially destructive.";

impl PermissionMode {
    pub(super) fn requires_confirmation(self, name: &str, arguments: &Value) -> bool {
        if !crate::mcp_tools::is_mutation(name) {
            return false;
        }
        let native_approval = crate::mcp_tools::ApprovalAction::for_call(name, arguments);
        match self {
            // An unconditional native review already asks about this exact modification.
            Self::Ask => native_approval.is_none_or(|action| action.is_conditional()),
            Self::Auto => native_approval.is_none() && crate::mcp_tools::assistant_destructive_action(name, arguments),
            Self::Yolo => false,
        }
    }

    pub(super) fn should_review_for_destruction(self, name: &str, arguments: &Value) -> bool {
        matches!(self, Self::Auto) && crate::mcp_tools::is_mutation(name)
            && crate::mcp_tools::assistant_destructive_action(name, arguments)
    }
}

impl Server {
    pub(super) async fn confirm_assistant_call(
        self: &Arc<Self>,
        run: &AssistantRun,
        name: &str,
        arguments: &Value,
        auto_flagged: bool,
    ) -> Result<(), String> {
        self.check_provider_run(run).map_err(|_| super::STOPPED)?;
        let app = self
            .approval_window
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .ok_or("Open the Cockpit window to approve this Assistant action.")?;
        let window = app
            .get_webview_window("main")
            .ok_or("Open the Cockpit window to approve this Assistant action.")?;
        let target = safe_preview(arguments);
        let note = if auto_flagged { format!("\n\n{AUTO_DESTRUCTIVE_NOTE}") } else { String::new() };
        let (send, receive) = tokio::sync::oneshot::channel();
        app.dialog()
            .message(format!("Allow the Assistant to run {name}?{target}{note}\n\nThis approval applies to this request once."))
            .title("Assistant permission")
            .parent(&window)
            .buttons(MessageDialogButtons::OkCancelCustom("Allow once".into(), "Decline".into()))
            .show(move |approved| {
                let _ = send.send(approved);
            });
        wait_for_decision(run, receive).await?;
        self.check_provider_run(run)
            .map_err(|_| super::STOPPED.into())
    }
}

pub(super) fn safe_preview(arguments: &Value) -> String {
    [
        "action",
        "name",
        "id",
        "profileId",
        "gameId",
        "controllerId",
        "gatewayId",
        "expectedRevision",
        "scope",
        "mode",
        "enabled",
        "operationId",
    ]
    .into_iter()
    .filter_map(|key| {
        let value = match &arguments[key] {
            Value::String(value) => value.clone(),
            Value::Bool(value) => value.to_string(),
            Value::Number(value) => value.to_string(),
            _ => return None,
        };
        let value: String = value
            .chars()
            .filter(|ch| !ch.is_control())
            .take(100)
            .collect();
        Some(format!("\n{key} = {value}"))
    })
    .collect()
}

async fn wait_for_decision(
    run: &AssistantRun,
    decision: tokio::sync::oneshot::Receiver<bool>,
) -> Result<(), String> {
    tokio::select! {
        biased;
        _ = run.cancelled() => Err(super::STOPPED.into()),
        result = tokio::time::timeout(std::time::Duration::from_secs(120), decision) => {
            match result {
                Ok(Ok(true)) => Ok(()),
                _ => Err("The Assistant action was declined or its approval expired.".into()),
            }
        }
    }
}

#[cfg(test)]
#[path = "permissions_tests.rs"]
mod tests;
