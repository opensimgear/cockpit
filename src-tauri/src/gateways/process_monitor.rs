use super::*;

/// A pending decision binds one observed process and the monitor's cancel generation.
pub(crate) struct ProcessMonitorApproval {
    client: String,
    client_epoch: u64,
    game_id: String,
    target: crate::games::ProcessMonitorTarget,
    generation: u64,
}

impl ProcessMonitorApproval {
    pub(crate) fn generation(&self) -> u64 {
        self.generation
    }
}

impl GatewayManager {
    pub(crate) fn mcp_process_monitor_preview(
        &self,
        game_id: &str,
        authorization: &McpAuthorization,
    ) -> Result<ProcessMonitorApproval, String> {
        let client_epoch = authorization
            .epoch
            .ok_or("A registered MCP client is required for process monitoring approval.")?;
        let _profile = self
            .profile_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        let _game = self
            .game_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        let _shutdown = self
            .storage_commit
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        self.check_monitor_approval_admission(authorization)?;
        let target = self.games.process_monitor_target(game_id)?;
        let generation = crate::xplane::permissions::approval_generation(&target.integration);
        Ok(ProcessMonitorApproval {
            client: authorization.client.clone(),
            client_epoch,
            game_id: game_id.into(),
            target,
            generation,
        })
    }

    pub(crate) fn mcp_approved_process_monitor(
        &self,
        plan: &ProcessMonitorApproval,
        authorization: McpAuthorization,
    ) -> Value {
        let result: Result<Value, String> = (|| {
            if authorization.client != plan.client || authorization.epoch != Some(plan.client_epoch)
            {
                return Err(
                    "MCP authorization does not match the reviewed process monitor request.".into(),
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
            let _shutdown = self
                .storage_commit
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            self.check_monitor_approval_admission(&authorization)?;
            let target = self
                .games
                .process_monitor_target(&plan.game_id)
                .map_err(|_| {
                    "The observed game process changed after review. Request approval again."
                })?;
            if target != plan.target {
                return Err(
                    "The observed game process changed after review. Request approval again."
                        .into(),
                );
            }
            self.check_mcp_authorization(Some(&authorization))?;
            crate::xplane::permissions::enable_approved(
                &target.integration,
                target.process,
                plan.generation,
                &plan.client,
            )?;
            Ok(
                json!({"gameId":plan.game_id,"processMonitor":crate::xplane::permissions::status(&target.integration)}),
            )
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"gameProcessMonitor":receipt}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn check_monitor_approval_admission(
        &self,
        authorization: &McpAuthorization,
    ) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit gateway manager has closed.".into());
        }
        if !cfg!(windows) || !self.profile_native {
            return Err("Process monitoring approval requires the native Windows Cockpit.".into());
        }
        self.check_mcp_authorization(Some(authorization))
    }

    pub(super) fn process_monitor_cancel_request(
        &self,
        request: &Value,
        authorization: Option<&McpAuthorization>,
    ) -> Value {
        if self.closed.load(Ordering::Acquire)
            || request.to_string().len() > 65_536
            || !request["clientId"]
                .as_str()
                .is_some_and(|id| crate::protocol::identifier(id, 16, 80))
        {
            return json!({"ok":false,"error":"Invalid process monitoring client or closed Cockpit."});
        }
        // Cancel never waits for profile takeover, game metadata admission or
        // the controller coordinator. The permission service revokes first.
        let cancelled = {
            let _authorized = match self.mcp_authorization_guard(authorization) {
                Ok(guard) => guard,
                Err(error) => return json!({"ok":false,"error":error}),
            };
            self.games.request(request)
        };
        match cancelled {
            Ok(()) => json!({"ok":true,"state":{"games":self.games.status()}}),
            Err(error) => json!({"ok":false,"error":error.chars().take(512).collect::<String>()}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn process_monitor_preview_requires_registered_observed_game() {
        let mut manager = GatewayManager::mcp_test_manager();
        manager.profile_native = true;
        let client = "monitor-preview-client";
        manager.mcp_authorize_client(client, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let error = match manager.mcp_process_monitor_preview("missing-monitor-fixture", &authorization) {
            Ok(_) => panic!("A missing game must not produce an approval plan"),
            Err(error) => error,
        };
        assert!(error.contains("registered game"), "{error}");
        manager.shutdown();
    }

    #[cfg(not(windows))]
    #[test]
    fn process_monitor_preview_rejects_non_windows_even_when_native_flag_is_set() {
        let mut manager = GatewayManager::mcp_test_manager();
        manager.profile_native = true;
        let client = "monitor-non-windows-preview-client";
        manager.mcp_authorize_client(client, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let error = match manager.mcp_process_monitor_preview("missing-monitor-fixture", &authorization) {
            Ok(_) => panic!("Non-Windows builds must not produce a process monitor approval plan"),
            Err(error) => error,
        };
        assert!(error.contains("native Windows"), "{error}");
        manager.shutdown();
    }

    #[cfg(windows)]
    #[test]
    fn process_monitor_approval_rechecks_client_deadline_and_observed_identity() {
        let mut manager = GatewayManager::mcp_test_manager();
        manager.profile_native = true;
        let client = "observed-monitor-client";
        let other = "another-monitor-client";
        manager.mcp_authorize_client(client, true);
        manager.mcp_authorize_client(other, true);
        let authorization = manager.mcp_approval_authorization(client).unwrap();
        let plan = ProcessMonitorApproval {
            client: client.into(),
            client_epoch: authorization.epoch.unwrap(),
            game_id: "missing-monitor-fixture".into(),
            generation: 0,
            target: crate::games::ProcessMonitorTarget {
                integration: "x-plane-11".into(),
                process: crate::game_discovery::ProcessIdentity {
                    pid: 42,
                    epoch: 1,
                    path: "C:/Fixture/X-Plane.exe".into(),
                },
            },
        };
        let unrelated = manager.mcp_approval_authorization(other).unwrap();
        let denied = manager.mcp_approved_process_monitor(&plan, unrelated);
        assert!(
            denied["error"].as_str().unwrap().contains("does not match"),
            "{denied}"
        );
        let expired = authorization.clone().valid_until(std::time::Instant::now());
        let denied = manager.mcp_approved_process_monitor(&plan, expired);
        assert!(
            denied["error"].as_str().unwrap().contains("expired"),
            "{denied}"
        );
        let denied = manager.mcp_approved_process_monitor(&plan, authorization);
        assert!(
            denied["error"]
                .as_str()
                .unwrap()
                .contains("observed game process changed"),
            "{denied}"
        );
        manager.shutdown();
    }
}
