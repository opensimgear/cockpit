use super::*;

impl GatewayManager {
    /// Capture the saved artwork-reset proposal while retaining its registered
    /// client's native authorization and exact library revision.
    pub(crate) fn mcp_game_artwork_reset_preview(
        &self,
        game_id: &str,
        authorization: &McpAuthorization,
    ) -> Result<(u64, String), String> {
        if authorization.epoch.is_none() {
            return Err(
                "MCP artwork reset approval requires an authorized registered client.".into(),
            );
        }
        let _profile = self
            .profile_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        let _game = self
            .game_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit gateway manager has closed.".into());
        }
        self.check_mcp_authorization(Some(authorization))?;
        self.games.artwork_reset_preview(game_id)
    }

    /// Apply only the reviewed reset, pinned to the exact saved library
    /// revision captured by the MCP adapter.
    pub(crate) fn mcp_approved_game_artwork_reset(
        &self,
        request: Value,
        mut authorization: McpAuthorization,
    ) -> Value {
        let exact_fields = request.as_object().is_some_and(|object| {
            object.keys().all(|key| {
                ["command", "clientId", "gameId", "path", "expectedRevision"]
                    .contains(&key.as_str())
            })
        });
        if !exact_fields
            || request["command"] != "game_background_save"
            || request["clientId"].as_str() != Some(authorization.client.as_str())
            || request["gameId"].as_str().is_none()
            || request.get("path") != Some(&Value::Null)
            || authorization.epoch.is_none()
        {
            return self.error(
                "MCP approval does not authorize this artwork reset request.",
                None,
            );
        }
        if request["expectedRevision"].as_u64().is_none() {
            return self.error("Provide the exact observed game library revision.", None);
        }
        authorization.approved_game_artwork_reset = true;
        self.request_checked(request, None, true, Some(authorization))
    }
}

#[cfg(test)]
#[test]
fn artwork_reset_requires_exact_registered_approval_and_revision() {
    let manager = GatewayManager::mcp_test_manager();
    let client = crate::mcp_tools::native_client("artwork-reset");
    manager.mcp_authorize_client(&client, true);
    let directory = crate::test_directory();
    let executable = directory.path().join("Game.exe");
    std::fs::write(&executable, b"fixture").unwrap();
    let added = manager.mcp_request(json!({
        "command":"game_add", "clientId":client, "name":"Fixture Game",
        "installPath":directory.path(), "executable":executable
    }));
    assert_eq!(added["ok"], true, "{added}");
    let game_id = added["state"]["games"]["addedGameId"].as_str().unwrap();
    let image = directory.path().join("background.png");
    image::RgbImage::new(32, 24).save(&image).unwrap();
    let saved = manager.request(json!({
        "command":"game_background_save", "clientId":"native-ui-background",
        "gameId":game_id, "path":image
    }));
    assert_eq!(saved["ok"], true, "{saved}");

    let authorization = manager.mcp_approval_authorization(&client).unwrap();
    let (revision, name) = manager
        .mcp_game_artwork_reset_preview(game_id, &authorization)
        .unwrap();
    assert_eq!(name, "Fixture Game");
    assert_eq!(manager.games.status()["libraryRevision"], revision);

    let raw = manager.mcp_request(json!({
        "command":"game_background_save", "clientId":client,
        "gameId":game_id, "path":null
    }));
    assert_eq!(raw["ok"], false);
    assert!(manager.games.status()["catalogue"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["id"] == game_id)
        .unwrap()["background"]["image"]
        .is_string());

    let mut extra = json!({
        "command":"game_background_save", "clientId":client,
        "gameId":game_id, "path":null, "expectedRevision":revision
    });
    extra["positionX"] = json!(12.0);
    assert_eq!(
        manager.mcp_approved_game_artwork_reset(extra, authorization.clone())["ok"],
        false
    );

    let mut stale = json!({
        "command":"game_background_save", "clientId":client,
        "gameId":game_id, "path":null, "expectedRevision":revision
    });
    let renamed = manager.mcp_request(json!({
        "command":"game_save", "clientId":client, "gameId":game_id,
        "name":"Changed after preview"
    }));
    assert_eq!(renamed["ok"], true, "{renamed}");
    let stale_result =
        manager.mcp_approved_game_artwork_reset(stale.clone(), authorization.clone());
    assert_eq!(stale_result["ok"], false, "{stale_result}");
    assert!(stale_result["error"].as_str().unwrap().contains("changed"));

    stale["expectedRevision"] = manager.games.status()["libraryRevision"].clone();
    let approved = manager.mcp_approved_game_artwork_reset(stale, authorization);
    assert_eq!(approved["ok"], true, "{approved}");
    assert!(manager.games.status()["catalogue"]
        .as_array()
        .unwrap()
        .iter()
        .find(|game| game["id"] == game_id)
        .unwrap()["background"]
        .is_null());
    manager.shutdown();
}
