//! Native confirmation shown for MCP profile deletion requests.

use tauri_plugin_dialog::{
    DialogExt, MessageDialogButtons, MessageDialogKind, MessageDialogResult,
};

const APPROVE: &str = "Delete profile";
const DENY: &str = "Keep profile";
const CANCEL: &str = "Cancel";

pub(super) fn show(
    app: &tauri::AppHandle,
    profile_name: &str,
    profile_id: &str,
    revision: u64,
    requester: &str,
    decide: impl FnOnce(bool) + Send + 'static,
) {
    let message = format!(
        "An MCP client is requesting a profile deletion.\n\nProfile: {}\nProfile ID: {}\nRevision: {}\nRequester: {}\n\nDeleting this profile cannot be undone. Allow this request?",
        bounded_display(profile_name, 120),
        bounded_display(profile_id, 120),
        revision,
        bounded_display(requester, 80),
    );

    app.dialog()
        .message(message)
        .title("Approve profile deletion?")
        .kind(MessageDialogKind::Warning)
        // The dialog plugin has no default-button option. Put the deny choice
        // first so platforms that default to the first button fail closed.
        .buttons(MessageDialogButtons::YesNoCancelCustom(
            DENY.to_owned(),
            APPROVE.to_owned(),
            CANCEL.to_owned(),
        ))
        .show_with_result(move |result| {
            decide(result == MessageDialogResult::Custom(APPROVE.to_owned()));
        });
}

fn bounded_display(value: &str, max_chars: usize) -> String {
    let mut output = String::new();
    let mut chars = value.chars();
    for ch in chars.by_ref().take(max_chars) {
        if ch.is_control() || ch.is_whitespace() {
            if !output.ends_with(' ') {
                output.push(' ');
            }
        } else {
            output.push(ch);
        }
    }
    if chars.next().is_some() {
        output.push('…');
    }
    output.trim().to_owned()
}
