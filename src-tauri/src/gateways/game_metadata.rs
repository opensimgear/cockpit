//! Game library metadata and artwork. Passive reads stay outside profile
//! admission. Writes prepare first and recheck authority before committing.
use super::{
    empty_state, learning_interrupt, GatewayManager, McpAuthorization, GAME_METADATA_REQUEST_LIMIT,
};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;

fn valid_request(request: &Value, limit: usize) -> bool {
    request.to_string().len() <= limit
        && request["clientId"]
            .as_str()
            .is_some_and(|id| crate::protocol::identifier(id, 16, 80))
}

fn changes_registration(command: &str) -> bool {
    matches!(
        command,
        "game_add"
            | "game_save"
            | "game_rescan"
            | "game_remove"
            | "game_discovery_apply"
            | "game_installation_select"
    )
}

impl GatewayManager {
    pub(super) fn dispatch_game_metadata(
        &self,
        command: &str,
        request: &Value,
        native_authorization: Option<&McpAuthorization>,
        passive_profile_reads: bool,
    ) -> Option<Value> {
        let response = match command {
            "game_metadata_get" => self.metadata_details(request, native_authorization),
            "game_artwork_list" | "game_artwork_preview" => self.artwork_options(request),
            "game_background_preview" => self.background_preview(request),
            _ if changes_registration(command)
                || matches!(
                    command,
                    "game_tag_definitions_save" | "game_tags_save" | "game_background_save"
                ) =>
            {
                self.game_metadata_request_at(
                    request,
                    native_authorization,
                    passive_profile_reads || native_authorization.is_some(),
                )
            }
            _ => return None,
        };
        Some(response)
    }

    fn metadata_details(
        &self,
        request: &Value,
        native_authorization: Option<&McpAuthorization>,
    ) -> Value {
        if self.closed.load(Ordering::Acquire) {
            return self.error("Cockpit gateway manager has closed.", None);
        }
        if !valid_request(request, 8192) {
            return self.error("Invalid game metadata request.", None);
        }
        match self.games.metadata_details(request) {
            Ok(metadata) => {
                if let Err(error) = self.check_mcp_authorization(native_authorization) {
                    return self.error(&error, None);
                }
                if self.closed.load(Ordering::Acquire) {
                    return self.error("Cockpit gateway manager has closed.", None);
                }
                json!({"ok":true,"state":{"gameMetadata":metadata}})
            }
            Err(error) => self.error(&error, None),
        }
    }

    fn artwork_options(&self, request: &Value) -> Value {
        if !valid_request(request, 8192) {
            return self.error("Invalid game artwork request.", None);
        }
        match self.games.artwork_options(request) {
            Ok(artwork) => json!({"ok":true,"state":{"gameArtwork":artwork}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn background_preview(&self, request: &Value) -> Value {
        if self.closed.load(Ordering::Acquire) {
            return self.error("Cockpit gateway manager has closed.", None);
        }
        if !valid_request(request, 65_536)
            || request.as_object().is_none_or(|object| {
                object
                    .keys()
                    .any(|key| !["command", "clientId", "path", "url"].contains(&key.as_str()))
            })
            || request.get("path").is_some_and(|value| !value.is_string())
            || request.get("url").is_some_and(|value| !value.is_string())
        {
            return self.error("Invalid background image preview request.", None);
        }
        match crate::game_artwork::preview(request["path"].as_str(), request["url"].as_str()) {
            Ok(image) => {
                let mut games = self.games.status();
                games["backgroundPreview"] = json!({"image":image});
                json!({"ok":true,"state":{"games":games}})
            }
            Err(error) => self.error(&error, None),
        }
    }

    pub(super) fn guard_game_registration(&self, request: &Value) -> Result<(), String> {
        let command = request["command"].as_str().unwrap_or("");
        if changes_registration(command) {
            if self.profile_pending.load(Ordering::Acquire) != 0 {
                return Err("Wait for profile activation or launch to finish before changing game registrations.".into());
            }
            let session = self
                .profile_session
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if let Some(active_game) = session.active_game_context() {
                if request["gameId"] == active_game
                    || matches!(command, "game_add" | "game_discovery_apply")
                {
                    return Err("Deactivate the selected game profile before changing its registration or importing installations.".into());
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    pub(super) fn game_metadata_request(
        &self,
        request: &Value,
        native_authorization: Option<&McpAuthorization>,
    ) -> Value {
        self.game_metadata_request_at(
            request,
            native_authorization,
            native_authorization.is_some(),
        )
    }

    fn game_metadata_request_at(
        &self,
        request: &Value,
        native_authorization: Option<&McpAuthorization>,
        mcp_request: bool,
    ) -> Value {
        if self.closed.load(Ordering::Acquire) {
            return self.error("Cockpit gateway manager has closed.", None);
        }
        if !request.is_object() || !valid_request(request, GAME_METADATA_REQUEST_LIMIT) {
            return self.error("Invalid game metadata client or request.", None);
        }
        // Manifest enumeration, image decoding and catalogue discovery happen
        // before admission. Stop must not wait for a slow library or source file.
        if request["command"] == "game_remove"
            && native_authorization.is_some_and(|authorization| !authorization.approved_game_remove)
        {
            return self.error(
                "MCP game removal requires an explicit approved request.",
                None,
            );
        }
        if mcp_request
            && request["command"] == "game_background_save"
            && request.get("path") == Some(&Value::Null)
            && !native_authorization
                .is_some_and(|authorization| authorization.approved_game_artwork_reset)
        {
            return self.error(
                "MCP game artwork reset requires an explicit approved request.",
                None,
            );
        }
        let preparation = if mcp_request {
            self.games.prepare_metadata_for_mcp(
                request,
                native_authorization
                    .is_some_and(|authorization| authorization.approved_discovery_apply),
                native_authorization
                    .is_some_and(|authorization| authorization.approved_tag_removal),
                native_authorization
                    .is_some_and(|authorization| authorization.approved_game_artwork_reset),
            )
        } else {
            self.games.prepare_metadata(request)
        };
        let prepared: crate::games::PreparedMetadata = match preparation {
            Ok(prepared) => prepared,
            Err(error) => return self.error(&error, None),
        };
        let committed =
            self.commit_game_metadata(request, prepared, native_authorization, mcp_request);
        // Collection and presentation reads are outside both admission guards.
        if committed.is_ok() {
            self.games.finish_metadata();
            if request["command"]
                .as_str()
                .is_some_and(changes_registration)
            {
                // Publish configured membership before acknowledging the change.
                let _ = self.profile_resources.refresh_native();
            }
            self.profile_wake.notify();
        }
        let mut response = match committed {
            Ok(()) => self.decorate(json!({"ok":true,"state":empty_state()}), None),
            Err(error) => self.error(&error, None),
        };
        response["state"]["games"] = self.games.status();
        response
    }

    fn commit_game_metadata(
        &self,
        request: &Value,
        prepared: crate::games::PreparedMetadata,
        authorization: Option<&McpAuthorization>,
        mcp_request: bool,
    ) -> Result<(), String> {
        let _profile = self
            .profile_admission
            .read()
            .unwrap_or_else(|poison| poison.into_inner());
        let _game = self
            .game_admission
            .write()
            .unwrap_or_else(|poison| poison.into_inner());
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit gateway manager has closed.".into());
        }
        self.check_mcp_authorization(authorization)?;
        if mcp_request
            && prepared.destructive_discovery_count > 0
            && !authorization.is_some_and(|auth| auth.approved_discovery_apply)
        {
            return Err(
                "MCP destructive discovery changes require an explicit approved request.".into(),
            );
        }
        if mcp_request
            && prepared.removed_tag_count > 0
            && !authorization.is_some_and(|auth| auth.approved_tag_removal)
        {
            return Err("MCP tag removal requires an explicit approved request.".into());
        }
        self.guard_game_registration(request)?;
        if learning_interrupt(request) {
            self.invalidate_learning();
        }
        self.games.commit_metadata(prepared)
    }
}
