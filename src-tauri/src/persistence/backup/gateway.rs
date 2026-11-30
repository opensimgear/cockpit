//! Typed UI/MCP gateway. All native effects finish before restore is queued.
use super::*;
use crate::persistence::backup::RestartApproval;

impl GatewayManager {
    pub(crate) fn mcp_storage_restart_preview(
        &self,
        authorization: &McpAuthorization,
    ) -> Result<RestartApproval, String> {
        self.check_mcp_authorization(Some(authorization))?;
        self.storage.restart_preview()
    }

    pub(crate) fn mcp_approved_storage_restart(
        &self,
        plan: RestartApproval,
        authorization: McpAuthorization,
    ) -> Value {
        let result = self.storage.restart_admitted(Some(&plan), || {
            let policy = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
            self.check_mcp_authorization(Some(&authorization))?;
            Ok(policy)
        });
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"storage":receipt}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn check_storage_authorization(
        &self,
        authorization: Option<&McpAuthorization>,
    ) -> Result<(), String> {
        self.check_mcp_authorization(authorization)?;
        if let Some(expected) =
            authorization.and_then(|authorization| authorization.storage_epoch.as_deref())
        {
            if self.storage.epoch()? != expected {
                return Err("Backup database epoch changed. Request a new approval.".into());
            }
        }
        Ok(())
    }
    fn check_open_storage(&self, authorization: Option<&McpAuthorization>) -> Result<(), String> {
        self.check_storage_authorization(authorization)?;
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit is stopped for restore. Restart to continue.".into());
        }
        Ok(())
    }

    fn admit_storage_commit(
        &self,
        authorization: Option<&McpAuthorization>,
    ) -> Result<(std::sync::RwLockReadGuard<'_, ()>, std::sync::MutexGuard<'_, ()>), String> {
        let policy = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
        self.check_open_storage(authorization)?;
        Ok((policy, commit))
    }

    pub(super) fn storage_request(
        &self,
        request: &Value,
        authorization: Option<&McpAuthorization>,
    ) -> Value {
        let mut stopped_for_restore = false;
        let result: Result<Value, String> = (|| {
            self.check_storage_authorization(authorization)?;
            let command = request["command"].as_str().unwrap_or("");
            let fields = match command {
                "storage_status" | "storage_restart" => vec!["command", "clientId"],
                "storage_cancel_create" => vec!["command", "clientId", "createId"],
                "storage_create" => vec!["command", "clientId", "expectedRevision"],
                "storage_remove" => vec!["command", "clientId", "expectedRevision", "id"],
                "storage_restore" => {
                    vec!["command", "clientId", "expectedRevision", "id", "confirmed"]
                }
                _ => return Err("Unknown storage operation.".into()),
            };
            if request
                .as_object()
                .is_none_or(|object| object.keys().any(|key| !fields.contains(&key.as_str())))
            {
                return Err("Unknown storage request field.".into());
            }
            if command == "storage_status" {
                return self.storage.status();
            }
            if command == "storage_restart" {
                return self.storage.restart();
            }
            if self.closed.load(Ordering::Acquire) {
                return Err("Cockpit is stopped for restore. Restart to continue.".into());
            }
            if command == "storage_cancel_create" {
                let id = request["createId"]
                    .as_str()
                    .and_then(|value| uuid::Uuid::parse_str(value).ok())
                    .ok_or("Provide the active backup creation ID.")?;
                return self.storage.cancel_create(id);
            }
            let expected = request["expectedRevision"]
                .as_u64()
                .ok_or("Provide the exact backup inventory revision.")?;
            match command {
                "storage_create" => self.storage.create_admitted(
                    expected,
                    || self.check_open_storage(authorization),
                    || self.admit_storage_commit(authorization),
                ),
                "storage_remove" => self.storage.remove_admitted(
                    request["id"].as_str().ok_or("Choose a saved backup.")?,
                    expected,
                    || self.admit_storage_commit(authorization),
                ),
                "storage_restore" => {
                    if request["confirmed"] != true {
                        return Err("Confirm replacement of saved settings and invalidation of current credentials.".into());
                    }
                    let id = request["id"].as_str().ok_or("Choose a saved backup.")?;
                    self.storage.queue_admitted(id, expected, || {
                      {
                        let _profile = self
                            .profile_admission
                            .write()
                            .unwrap_or_else(|p| p.into_inner());
                        let _game = self
                            .game_admission
                            .write()
                            .unwrap_or_else(|p| p.into_inner());
                        self.check_storage_authorization(authorization)?;
                        if self.closed.load(Ordering::Acquire) {
                            return Err("Cockpit is stopped for restore. Restart to continue.".into());
                        }
                        self.guard_learning()?;
                        let session = self
                            .profile_session
                            .lock()
                            .unwrap_or_else(|p| p.into_inner());
                        if session.status().state != crate::profile_session::State::Stopped
                            || session.status().owner.is_some()
                            || self.profile_pending.load(Ordering::Acquire) != 0
                            || self.games.active()
                            || self.games.recovery_pending()
                        {
                            return Err("Stop the profile and finish recovery or game setup before restoring a backup.".into());
                        }
                        self.stop_runtime_for_restore();
                        stopped_for_restore = true;
                      }
                      // The restore outcome still needs the Activity writer.
                      self.shutdown_services(true);
                      if self
                        .profile_session
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .status()
                        .state
                        != crate::profile_session::State::Stopped
                      {
                        return Err("Cleanup requires attention. Current data was preserved; restart and recover before restoring.".into());
                      }
                      Ok(())
                    }, || {
                        let admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
                        // Cleanup has intentionally closed this runtime. The
                        // original ticket must still authorize durable intent.
                        self.check_storage_authorization(authorization)?;
                        Ok(admission)
                    })
                }
                _ => Err("Unknown storage operation.".into()),
            }
        })();
        if stopped_for_restore {
            // Backup controls and native admission have been released. The
            // original restore ticket remained valid through the intent write.
            self.notify_mcp_restore_stop();
        }
        match result {
            Ok(value) => json!({"ok":true,"state":{"storage":value}}),
            Err(error) => json!({"ok":false,"error":error}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn approved_fixture() -> (tempfile::TempDir, GatewayManager, Value, Value, String) {
        let directory = crate::test_directory();
        let database =
            osg_persistence::Database::open(directory.path().join("cockpit.sqlite3")).unwrap();
        let epoch = json!(database.epoch());
        let manager =
            GatewayManager::mcp_test_manager_with_backup(database, directory.path().to_owned());
        let client = crate::mcp_tools::native_client("storage-approval-native-tests");
        manager.mcp_authorize_client(&client, true);
        let created = manager
            .request(json!({"command":"storage_create","clientId":client,"expectedRevision":0}));
        assert_eq!(created["ok"], true, "{created}");
        let request = json!({"command":"storage_remove","clientId":client,
            "id":created["state"]["storage"]["backup"]["id"],"expectedRevision":1});
        (directory, manager, epoch, request, client)
    }
    #[test]
    fn storage_approval_retains_command_client_epoch_revision_and_original_ticket() {
        let (_directory, manager, epoch, request, client) = approved_fixture();
        let authorization = manager.mcp_approval_authorization(&client).unwrap();
        let mut wrong_command = request.clone();
        wrong_command["command"] = json!("storage_create");
        assert_eq!(
            manager.mcp_approved_storage(wrong_command, epoch.clone(), authorization.clone())["ok"],
            false
        );
        let mut wrong_client = request.clone();
        wrong_client["clientId"] = json!("another-native-client");
        assert_eq!(
            manager.mcp_approved_storage(wrong_client, epoch.clone(), authorization.clone())["ok"],
            false
        );
        for invalid in [
            Value::Null,
            json!(3),
            json!(""),
            json!("another-database-epoch"),
        ] {
            assert_eq!(
                manager.mcp_approved_storage(request.clone(), invalid, authorization.clone())["ok"],
                false
            );
        }
        let mut restore = request.clone();
        restore["command"] = json!("storage_restore");
        assert_eq!(
            manager.mcp_approved_storage(restore.clone(), epoch.clone(), authorization.clone())
                ["ok"],
            false
        );
        restore["confirmed"] = json!(true);
        restore["expectedRevision"] = json!(0);
        assert_eq!(
            manager.mcp_approved_storage(restore, epoch.clone(), authorization.clone())["ok"],
            false
        );
        assert!(!manager.closed.load(Ordering::Acquire));
        let expired = authorization.clone().valid_until(std::time::Instant::now());
        assert!(
            manager.mcp_approved_storage(request.clone(), epoch.clone(), expired)["error"]
                .as_str()
                .unwrap()
                .contains("expired")
        );
        manager.mcp_authorize_client(&client, false);
        manager.mcp_authorize_client(&client, true);
        assert_eq!(
            manager.mcp_approved_storage(request.clone(), epoch.clone(), authorization)["ok"],
            false
        );
        assert_eq!(
            manager.storage.status().unwrap()["backups"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
        let fresh = manager.mcp_approval_authorization(&client).unwrap();
        assert_eq!(
            manager.mcp_approved_storage(request, epoch, fresh)["ok"],
            true
        );
        assert_eq!(manager.storage.status().unwrap()["backups"], json!([]));
    }
    #[test]
    fn approved_restore_closes_runtime_and_queues_intent_with_original_ticket() {
        let (_directory, manager, epoch, mut request, client) = approved_fixture();
        request["command"] = json!("storage_restore");
        request["confirmed"] = json!(true);
        let authorization = manager.mcp_approval_authorization(&client).unwrap();
        let result = manager.mcp_approved_storage(request, epoch, authorization);
        assert_eq!(result["ok"], true, "{result}");
        assert!(manager.closed.load(Ordering::Acquire));
        assert_eq!(manager.storage.status().unwrap()["restartRequired"], true);
    }
    #[test]
    fn remove_rechecks_revocation_close_and_deadline_after_waiting_for_native_admission() {
        use std::time::{Duration, Instant};
        for boundary in ["revocation", "close", "deadline"] {
            let (_directory, manager, epoch, request, client) = approved_fixture();
            let manager = Arc::new(manager);
            let deadline = Instant::now() + Duration::from_secs(1);
            let mut authorization = manager.mcp_approval_authorization(&client).unwrap();
            if boundary == "deadline" {
                authorization = authorization.valid_until(deadline);
            }
            let broker = manager.observations.broker();
            let mut observation = broker
                .subscribe("storage-admission-test", "ui", "storage.backups")
                .unwrap();
            let admission = manager.profile_admission.write().unwrap();
            let worker = manager.clone();
            let pending = std::thread::spawn(move || {
                worker.mcp_approved_storage(request, epoch, authorization)
            });
            let wait_until = Instant::now() + Duration::from_secs(3);
            loop {
                if let Some(event) = observation.try_recv().unwrap() {
                    if event
                        .payload
                        .is_some_and(|payload| payload["phase"] == "removing")
                    {
                        break;
                    }
                }
                assert!(
                    Instant::now() < wait_until,
                    "remove did not reach native admission: {boundary}"
                );
                std::thread::sleep(Duration::from_millis(1));
            }
            match boundary {
                "revocation" => manager.set_mcp_authorization_admitted(&client, false),
                "close" => manager.closed.store(true, Ordering::Release),
                _ => std::thread::sleep(
                    deadline.saturating_duration_since(Instant::now()) + Duration::from_millis(1),
                ),
            }
            drop(admission);
            let result = pending.join().unwrap();
            assert_eq!(result["ok"], false, "{boundary}: {result}");
            assert_eq!(manager.storage.status().unwrap()["revision"], 1);
            assert_eq!(
                manager.storage.status().unwrap()["backups"]
                    .as_array()
                    .unwrap()
                    .len(),
                1
            );
        }
    }
    #[test]
    fn backup_create_rechecks_shutdown_and_original_authority_before_saving() {
        use std::time::{Duration, Instant};

        for should_close in [true, false] {
            let (directory, manager, _, _, client) = approved_fixture();
            let manager = Arc::new(manager);
            let mut events = manager.observations.broker()
                .subscribe("backup-create-admission", "ui", "storage.backups").unwrap();
            let policy = manager.profile_admission.write().unwrap();
            let commit = manager.storage_commit.lock().unwrap();
            let worker = manager.clone();
            let owner = client.clone();
            let pending = std::thread::spawn(move || worker.request(json!({
                "command":"storage_create", "clientId":owner,"expectedRevision":1
            })));
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                if pending.is_finished() || events.try_recv().unwrap().is_some_and(|event| {
                    event.payload.is_some_and(|payload| payload["phase"] == "creating")
                }) {
                    break;
                }
                assert!(Instant::now() < deadline, "backup creation did not start");
                std::thread::sleep(Duration::from_millis(1));
            }
            let error = if should_close {
                manager.closed.store(true, Ordering::Release);
                "stopped for restore"
            } else {
                manager.set_mcp_authorization_admitted(&client, false);
                manager.set_mcp_authorization_admitted(&client, true);
                "authorization was revoked or changed"
            };
            drop(commit);
            drop(policy);
            let result = pending.join().unwrap();
            assert_eq!(result["ok"], false, "{result}");
            assert!(result["error"].as_str().unwrap().to_lowercase().contains(error), "{result}");
            assert_eq!(manager.storage.status().unwrap()["revision"], 1);
            assert_eq!(std::fs::read_dir(directory.path().join("backups")).unwrap().count(), 1);
        }
    }

    #[test]
    fn restore_requires_confirmation_stopped_owner_and_closed_runtime_before_queue() {
        let directory = crate::test_directory();
        let database =
            osg_persistence::Database::open(directory.path().join("cockpit.sqlite3")).unwrap();
        let mut manager = GatewayManager::mcp_test_manager();
        manager.storage = crate::persistence::backup::Runtime::fixture(
            database.clone(),
            directory.path().to_owned(),
        );
        let request = |command: &str, fields: Value| {
            let mut request = fields;
            request["command"] = json!(command);
            request["clientId"] = json!("storage-native-unit-test");
            manager.request(request)
        };
        assert_eq!(
            request("storage_status", json!({}))["state"]["storage"]["revision"],
            0
        );
        assert_eq!(request("storage_create", json!({}))["ok"], false);
        assert_eq!(
            request(
                "storage_create",
                json!({"expectedRevision":0,"path":"unsafe"})
            )["ok"],
            false
        );
        let created = request("storage_create", json!({"expectedRevision":0}));
        assert_eq!(created["ok"], true, "{created}");
        let id = &created["state"]["storage"]["backup"]["id"];
        assert_eq!(
            request("storage_restore", json!({"id":id,"expectedRevision":1}))["ok"],
            false
        );
        let applied = request(
            "profile_apply",
            json!({"id":osg_profiles::DEFAULT_PROFILE_ID,"expectedRevision":1}),
        );
        assert_eq!(applied["ok"], true, "{applied}");
        let blocked = request(
            "storage_restore",
            json!({"id":id,"expectedRevision":1,"confirmed":true}),
        );
        assert_eq!(blocked["ok"], false);
        assert!(!manager.closed.load(Ordering::Acquire));
        assert!(database
            .read("storage", "pending-restore")
            .unwrap()
            .is_none());
        assert_eq!(request("profile_stop", json!({}))["ok"], true);
        let queued = request(
            "storage_restore",
            json!({"id":id,"expectedRevision":1,"confirmed":true}),
        );
        assert_eq!(queued["ok"], true, "{queued}");
        assert!(manager.closed.load(Ordering::Acquire));
        assert!(database
            .read("storage", "pending-restore")
            .unwrap()
            .is_some());
        assert_eq!(
            request("storage_remove", json!({"id":id,"expectedRevision":1}))["ok"],
            false
        );
        assert_eq!(
            request("storage_status", json!({}))["state"]["storage"]["restartRequired"],
            true
        );
    }
}
