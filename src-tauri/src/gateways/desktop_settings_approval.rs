use super::*;

/// A desktop settings proposal is bound to the exact saved revision, owner,
/// client authorization and native admission generation observed at preview.
pub struct DesktopSettingsApproval {
    client: String,
    authorization_epoch: u64,
    request: Value,
    expected_revision: String,
    expected_owner: Option<crate::profile_session::RunOwner>,
    generation: u64,
    enabled: bool,
    scope: crate::profile_desktop_settings::Scope,
}

impl DesktopSettingsApproval {
    pub fn summary(&self) -> String {
        format!(
            "{} desktop output for {} scope",
            if self.enabled { "Enable" } else { "Disable" },
            self.scope_label()
        )
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn scope_label(&self) -> &'static str {
        match &self.scope {
            crate::profile_desktop_settings::Scope::Application => "application",
            crate::profile_desktop_settings::Scope::DesktopWide => "desktop-wide",
        }
    }
}

impl GatewayManager {
    pub(crate) fn mcp_desktop_settings_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<DesktopSettingsApproval, String> {
        desktop_settings_approval_preview(self, request, authorization)
    }

    pub(crate) fn mcp_approved_desktop_settings(
        &self,
        approval: &DesktopSettingsApproval,
        authorization: McpAuthorization,
    ) -> Value {
        let result = self.apply_desktop_settings_approval(approval, &authorization);
        match result {
            Ok(response) => response,
            Err(error) => self.error(&error, None),
        }
    }

    fn apply_desktop_settings_approval(
        &self,
        approval: &DesktopSettingsApproval,
        authorization: &McpAuthorization,
    ) -> Result<Value, String> {
        if authorization.client != approval.client
            || authorization.epoch != Some(approval.authorization_epoch)
        {
            return Err("MCP approval does not authorize this desktop settings change.".into());
        }

        // Freshness checks are linearized under the profile write guard. None
        // may invalidate learning, stop a profile, or save settings until the
        // approval still matches the exact revision, owner and generation.
        let _admission = self
            .profile_admission
            .write()
            .unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.write().unwrap_or_else(|p| p.into_inner());
        let _shutdown = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit gateway manager has closed.".into());
        }
        self.check_mcp_authorization(Some(authorization))?;
        if self.profile_admission_epoch.load(Ordering::Acquire) != approval.generation {
            return Err(NATIVE_CONTROL_CHANGED.into());
        }
        let current = self.local_settings_snapshot(&json!({"scope":"desktop"}))?;
        if current["revision"].as_str() != Some(approval.expected_revision.as_str()) {
            return Err("Desktop settings changed after approval. Review the current settings again.".into());
        }
        if current["settings"]["readOnly"] == true {
            return Err("Existing desktop input settings are invalid; preserve and repair the file before changing enablement.".into());
        }
        self.profile_session
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .check_expected_owner(&approval.expected_owner)?;
        if !self.profile_native {
            return Err("Desktop settings approval requires the native Windows Cockpit.".into());
        }
        if approval.enabled && !crate::profile_desktop_settings::qualified() {
            return Err(crate::profile_desktop_settings::QUALIFICATION.into());
        }

        // The local route rechecks revision and owner, validates the typed
        // scope, then atomically claims this exact generation immediately
        // before learning invalidation, Stop and persistence.
        let mut request = approval.request.clone();
        request.as_object_mut().unwrap().remove("clientId");
        let settings = self.local_settings_request_approved_desktop(&request, approval.generation)?;
        Ok(self.decorate(json!({"ok":true,"state":{"localSettings":settings}}), None))
    }

    pub(super) fn claim_desktop_settings_generation(&self, expected: u64) -> Result<(), String> {
        self.profile_admission_epoch
            .compare_exchange(
                expected,
                expected.wrapping_add(1),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| NATIVE_CONTROL_CHANGED.to_owned())?;
        self.games.read_model_signal().wake_profile_admission();
        self.profile_activations.admission_changed();
        self.profile_learning.invalidate(
            "A native control/output request cancelled input learning. Restart explicitly when outputs are idle.",
        );
        Ok(())
    }
}

const NATIVE_CONTROL_CHANGED: &str = "Desktop settings admission changed after a newer native control. Review the current settings again.";

fn desktop_settings_approval_preview(
    manager: &GatewayManager,
    request: &Value,
    authorization: &McpAuthorization,
) -> Result<DesktopSettingsApproval, String> {
    let fields = [
        "command",
        "clientId",
        "scope",
        "expectedSettingsRevision",
        "expectedActiveOwner",
        "settings",
    ];
    if request.as_object().is_none_or(|object| {
        object.len() != fields.len() || object.keys().any(|key| !fields.contains(&key.as_str()))
    }) {
        return Err("Desktop settings approval request has unknown or missing fields.".into());
    }
    if request["clientId"].as_str() != Some(authorization.client.as_str())
        || authorization.epoch.is_none()
        || request["command"] != "profile_local_settings_save"
        || request["scope"] != "desktop"
    {
        return Err("MCP approval does not authorize this desktop settings change.".into());
    }
    let expected_revision = request["expectedSettingsRevision"]
        .as_str()
        .filter(|revision| revision.starts_with("sha256:") && revision.len() == 71)
        .ok_or("Provide the exact observed desktop settings revision.")?
        .to_owned();
    let expected_owner = serde_json::from_value::<Option<crate::profile_session::RunOwner>>(
        request["expectedActiveOwner"].clone(),
    )
    .map_err(|_| "Provide the exact observed active owner or null.".to_owned())?;
    let settings = &request["settings"];
    if settings.as_object().is_none_or(|object| {
        object.len() != 2 || object.keys().any(|key| !["enabled", "scope"].contains(&key.as_str()))
    }) || !settings["enabled"].is_boolean()
    {
        return Err("Desktop settings approval requires enabled and scope only.".into());
    }
    let scope = serde_json::from_value::<crate::profile_desktop_settings::Scope>(
        settings["scope"].clone(),
    )
    .map_err(|_| "Choose a supported desktop output scope.".to_owned())?;
    if !manager.profile_native {
        return Err("Desktop settings approval requires the native Windows Cockpit.".into());
    }
    if settings["enabled"] == true && !crate::profile_desktop_settings::qualified() {
        return Err(crate::profile_desktop_settings::QUALIFICATION.into());
    }

    let _admission = manager
        .profile_admission
        .read()
        .unwrap_or_else(|p| p.into_inner());
    manager.check_mcp_authorization(Some(authorization))?;
    let current = manager.local_settings_snapshot(&json!({"scope":"desktop"}))?;
    if current["revision"].as_str() != Some(expected_revision.as_str()) {
        return Err("Desktop settings revision conflict. Read the current settings and review the change again.".into());
    }
    if current["settings"]["readOnly"] == true {
        return Err("Existing desktop input settings are invalid; preserve and repair the file before changing enablement.".into());
    }
    manager
        .profile_session
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .check_expected_owner(&expected_owner)?;
    Ok(DesktopSettingsApproval {
        client: authorization.client.clone(),
        authorization_epoch: authorization.epoch.unwrap(),
        request: request.clone(),
        expected_revision,
        expected_owner,
        generation: manager.profile_admission_epoch.load(Ordering::Acquire),
        enabled: settings["enabled"].as_bool().unwrap(),
        scope,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn approved_desktop_settings_persist_once_in_an_isolated_process() {
        const CHILD: &str = "OSG_DESKTOP_SETTINGS_APPROVAL_TEST_CHILD";
        const TEST: &str = "gateways::desktop_settings_approval::tests::approved_desktop_settings_persist_once_in_an_isolated_process";
        let Some(isolated_anchor) = std::env::var_os(CHILD) else {
            let directory = crate::test_directory();
            let anchor = directory.path().join("dcs.json");
            let result = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", TEST, "--nocapture"])
                .env(CHILD, &anchor)
                .env("OSG_DCS_BIOS_CONFIG", &anchor)
                .env("OSG_SQLITE_DATABASE", directory.path().join("cockpit.sqlite3"))
                .output()
                .unwrap();
            assert!(result.status.success(), "{}\n{}", String::from_utf8_lossy(&result.stdout), String::from_utf8_lossy(&result.stderr));
            let saved = crate::profile_desktop_settings::Settings::open(Some(
                directory.path().join("desktop-input-v1.json"),
            ));
            assert!(saved.error.is_none(), "{:?}", saved.error);
            assert!(!saved.value.enabled);
            assert_eq!(saved.value.scope, crate::profile_desktop_settings::Scope::DesktopWide);
            return;
        };

        assert_eq!(crate::config_paths::config_path(), std::path::PathBuf::from(isolated_anchor));
        let mut manager = GatewayManager::mcp_test_manager();
        manager.profile_native = true;
        let client = "desktop-settings-success-client";
        manager.mcp_authorize_client(client, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let before = manager.local_settings_snapshot(&json!({"scope":"desktop"})).unwrap();
        let request = json!({
            "command":"profile_local_settings_save",
            "clientId":client,
            "scope":"desktop",
            "expectedSettingsRevision":before["revision"],
            "expectedActiveOwner":null,
            "settings":{"enabled":false,"scope":{"kind":"desktop-wide"}}
        });
        let approval = manager.mcp_desktop_settings_preview(&request, &authorization).unwrap();
        assert_eq!(approval.summary(), "Disable desktop output for desktop-wide scope");
        let expired = authorization.clone().valid_until(std::time::Instant::now());
        let denied = manager.mcp_approved_desktop_settings(&approval, expired);
        assert_eq!(denied["ok"], false, "{denied}");
        assert!(denied["error"].as_str().unwrap().contains("expired"));

        let response = manager.mcp_approved_desktop_settings(&approval, authorization.clone());
        assert_eq!(response["ok"], true, "{response}");
        let receipt = &response["state"]["localSettings"];
        assert_eq!(receipt["settings"]["enabled"], false);
        assert_eq!(receipt["settings"]["scope"]["kind"], "desktop-wide");
        assert_ne!(receipt["revision"], before["revision"]);
        assert_eq!(*receipt, manager.local_settings_snapshot(&json!({"scope":"desktop"})).unwrap());

        let replay = manager.mcp_approved_desktop_settings(&approval, authorization);
        assert_eq!(replay["ok"], false, "{replay}");
        assert!(replay["error"].as_str().unwrap().contains("newer native control"));
        manager.shutdown();
    }

    #[test]
    fn raw_mcp_desktop_settings_writes_are_denied_before_admission_changes() {
        let manager = GatewayManager::mcp_test_manager();
        let client = "desktop-settings-bypass-client";
        manager.mcp_authorize_client(client, true);
        let generation = manager.profile_admission_epoch.load(Ordering::Acquire);
        let requests = [
            json!({"command":"profile_local_settings_save","scope":"desktop","expectedSettingsRevision":"sha256:0000000000000000000000000000000000000000000000000000000000000000","expectedActiveOwner":null,"settings":{"enabled":true,"scope":{"kind":"desktop-wide"}}}),
            json!({"command":"profile_desktop_configure","enabled":true,"scope":{"kind":"desktop-wide"}}),
            json!({"command":"profile_desktop_capture_application"}),
        ];
        for mut request in requests {
            request["clientId"] = json!(client);
            let response = manager.mcp_request(request);
            assert_eq!(response["ok"], false, "{response}");
            assert!(response["error"].as_str().unwrap().contains("approval"));
            assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire), generation);
        }
        let direct = manager.request(json!({
            "command":"profile_desktop_configure",
            "clientId":client,
            "enabled":true,
            "scope":{"kind":"desktop-wide"}
        }));
        assert_eq!(direct["ok"], false, "{direct}");
        assert!(direct["error"].as_str().unwrap().contains("approval"));
        assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire), generation);
        let stop = manager.mcp_request(json!({"command":"profile_desktop_stop","clientId":client}));
        assert_eq!(stop["ok"], true, "{stop}");
        manager.shutdown();
    }

    #[cfg(windows)]
    #[test]
    fn stop_invalidates_desktop_settings_approval_before_any_write_side_effect() {
        let mut manager = GatewayManager::mcp_test_manager();
        manager.profile_native = true;
        let client = "desktop-settings-stale-client";
        manager.mcp_authorize_client(client, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let observed = manager
            .local_settings_snapshot(&json!({"scope":"desktop"}))
            .unwrap();
        let request = json!({
            "command":"profile_local_settings_save",
            "clientId":client,
            "scope":"desktop",
            "expectedSettingsRevision":observed["revision"],
            "expectedActiveOwner":null,
            "settings":{"enabled":false,"scope":{"kind":"application"}}
        });
        for (field, value, error) in [
            ("unexpected", json!(true), "unknown or missing fields"),
            ("command", json!("profile_desktop_configure"), "does not authorize"),
            ("expectedSettingsRevision", json!("bad"), "exact observed desktop settings revision"),
            ("expectedSettingsRevision", json!(format!("sha256:{}", "0".repeat(64))), "revision conflict"),
            ("expectedActiveOwner", json!("bad"), "exact observed active owner"),
            ("settings", json!({"enabled":false}), "requires enabled and scope"),
            ("settings", json!({"enabled":false,"scope":{"kind":"unknown"}}), "supported desktop output scope"),
        ] {
            let mut invalid = request.clone();
            invalid[field] = value;
            match manager.mcp_desktop_settings_preview(&invalid, &authorization) {
                Ok(_) => panic!("Invalid desktop settings proposal accepted: {invalid}"),
                Err(message) => assert!(message.contains(error), "{message}"),
            }
        }
        let approval = manager
            .mcp_desktop_settings_preview(&request, &authorization)
            .unwrap();
        manager.mcp_authorize_client("other-desktop-settings-client", true);
        let other = manager.mcp_approval_authorization("other-desktop-settings-client").unwrap();
        let denied = manager.mcp_approved_desktop_settings(&approval, other);
        assert_eq!(denied["ok"], false, "{denied}");
        assert!(denied["error"].as_str().unwrap().contains("does not authorize"));
        let stopped = manager.request(json!({"command":"profile_desktop_stop","clientId":client}));
        assert_eq!(stopped["ok"], true, "{stopped}");
        let after_stop_generation = manager.profile_admission_epoch.load(Ordering::Acquire);
        let response = manager.mcp_approved_desktop_settings(&approval, authorization);
        assert_eq!(response["ok"], false, "{response}");
        assert!(response["error"].as_str().unwrap().contains("newer native control"));
        assert_eq!(manager.profile_admission_epoch.load(Ordering::Acquire), after_stop_generation);
        assert_eq!(
            manager.local_settings_snapshot(&json!({"scope":"desktop"})).unwrap()["revision"],
            observed["revision"]
        );
        manager.shutdown();
    }
}
