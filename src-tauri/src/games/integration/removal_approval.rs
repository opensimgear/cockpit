use super::*;

#[derive(Clone)]
pub(crate) struct RemovalApproval {
    game: Value,
    settings: Value,
    revision: u64,
    target: Option<PathBuf>,
    dcs: Option<crate::dcs_setup::RemovalPlan>,
}

fn durable_revision(inner: &Inner) -> Result<u64, String> {
    let database = osg_persistence::Database::for_namespace(&inner.path)?;
    let (revision, record) = database.read_with_revision("games", "setup")?;
    let durable = record.map(|record| serde_json::from_slice::<Value>(&record.payload)
        .map_err(|_| "The saved integration settings cannot be verified.".to_owned())).transpose()?
        .unwrap_or(json!({"schemaVersion":1,"games":{}}));
    if durable != settings_snapshot(inner) {
        return Err("The saved integration settings changed externally. Reload before requesting approval.".into());
    }
    Ok(revision)
}

impl RemovalApproval {
    pub(crate) fn queues_job(&self) -> bool { self.dcs.is_some() }
    pub(crate) fn target_summary(&self) -> String {
        self.target.as_ref().map_or_else(
            || "Remove the saved native telemetry configuration.".into(),
            |target| format!("Remove the managed DCS integration from {}.", target.display()),
        )
    }
    fn check(&self, inner: &Inner) -> Result<(), String> {
        if inner.closed.load(Ordering::Acquire) {
            return Err("The integration setup runtime has closed.".into());
        }
        if settings_snapshot(inner) != self.settings || durable_revision(inner)? != self.revision {
            return Err("The approved integration settings revision changed. Request a new approval.".into());
        }
        Ok(())
    }
}

impl GameIntegrationSetup {
    pub(crate) fn removal_preview(
        &self, request: &Value, game: &Value, platform: Arc<dyn Platform>,
    ) -> Result<RemovalApproval, String> {
        let game = bound_game(game)?;
        let _admission = self.lock_admission();
        if self.inner.closed.load(Ordering::Acquire) || self.busy() {
            return Err("Wait for integration setup to finish before preparing removal.".into());
        }
        if !self.inner.native {
            return Err("Native integration setup is available on Windows.".into());
        }
        if let Some(error) = &self.inner.settings_error { return Err(error.clone()); }
        if self.pending() {
            return Err("Recover the interrupted DCS integration before removing it.".into());
        }
        let id = game["id"].as_str().ok_or("Choose an available telemetry integration.")?;
        let _writer = self.inner.settings_writer.lock().unwrap_or_else(|p| p.into_inner());
        let settings = settings_snapshot(&self.inner);
        let revision = durable_revision(&self.inner)?;
        let (target, dcs) = if id == "dcs" {
            if platform.find(&game)?.is_some() {
                return Err("Close DCS before removing its integration files.".into());
            }
            let checked = self.inner.inspect(&game, request.get("userFolder"));
            let target = folder(&checked["userFolder"])?;
            reject_game_install_folder(&target, &game)?;
            let plan = crate::dcs_setup::removal_plan(&target, &self.inner.work)?;
            (Some(target), Some(plan))
        } else if id.starts_with("assetto-corsa") || matches!(id, "x-plane-11" | "x-plane-12") {
            if !settings["games"][id].is_object() {
                return Err("That integration has no saved configuration to remove.".into());
            }
            (None, None)
        } else {
            return Err("Choose an available telemetry integration to remove.".into());
        };
        Ok(RemovalApproval { game, settings, revision, target, dcs })
    }

    pub(crate) fn remove_approved(
        &self,
        game: &Value,
        plan: RemovalApproval,
        platform: Arc<dyn Platform>,
        admit: crate::games::IntegrationRemovalAdmission,
        recheck: crate::games::IntegrationRemovalRecheck,
    ) -> Result<Option<String>, String> {
        let game = bound_game(game)?;
        let _admission = self.lock_admission();
        if game != plan.game {
            return Err("The approved integration installation changed. Request a new approval.".into());
        }
        if self.busy() || self.pending() {
            return Err("Wait for integration setup or recovery before removing it.".into());
        }
        plan.check(&self.inner)?;
        let id = game["id"].as_str().unwrap();
        if id != "dcs" {
            let mut draft = plan.settings.clone();
            draft["games"].as_object_mut().unwrap().remove(id);
            let mut commit = || {
                plan.check(&self.inner)?;
                commit_settings_at_revision(&self.inner, &plan.settings, draft.clone(), Some(plan.revision),
                    || recheck())
            };
            admit(false, &mut commit)?;
            self.refresh_admitted(std::slice::from_ref(&game));
            return Ok(None);
        }
        self.remove_dcs_approved(game, plan, platform, admit, recheck)
    }

    fn remove_dcs_approved(
        &self, game: Value, plan: RemovalApproval, platform: Arc<dyn Platform>,
        admit: crate::games::IntegrationRemovalAdmission,
        recheck: crate::games::IntegrationRemovalRecheck,
    ) -> Result<Option<String>, String> {
        if platform.find(&game)?.is_some() {
            return Err("Close DCS before removing its integration files.".into());
        }
        let target = plan.target.clone().ok_or("The DCS removal target is unavailable.")?;
        self.inner.cancel.store(false, Ordering::Release);
        self.inner.busy.store(true, Ordering::Release);
        let run = self.inner.publish_start(&game, json!({"state":"setting-up","message":"Removing DCS integration.",
            "progress":"Restoring export scripts and removing owned files","userFolder":target,
            "version":crate::dcs_setup::VERSION,"installed":true,"removable":true}));
        let run_id = run.clone();
        let inner = self.inner.clone();
        let mut worker = self.worker.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(previous) = worker.take() { let _ = previous.join(); }
        *worker = Some(thread::spawn(move || {
            let result = crate::dcs_setup::remove_planned(
                &target, &inner.work, plan.dcs.as_ref().map(|dcs| (dcs, inner.path.as_path(), plan.revision)),
                || inner.cancel.load(Ordering::Acquire),
                |message, percent| inner.publish_progress(&game, message, Some(percent)),
                || {
                    if platform.find(&game)?.is_some() {
                        Err("DCS started during integration removal. Close DCS before continuing.".into())
                    } else { Ok(()) }
                },
                |commit| admit(true, &mut || {
                    let _writer = inner.settings_writer.lock().unwrap_or_else(|p| p.into_inner());
                    plan.check(&inner)?;
                    commit()
                }),
                || recheck(),
            ).and_then(|_| {
                let mut draft = plan.settings.clone();
                draft["games"].as_object_mut().unwrap().remove("dcs");
                commit_settings_at_revision(&inner, &plan.settings, draft, Some(plan.revision), || Ok(()))?;
                Ok(())
            });
            let (record, mut status) = inner.inspect_scoped(&game);
            if status["userFolder"].is_null() {
                status["userFolder"] = json!(target);
                inner.decorate_removal("dcs", &mut status);
            }
            if let Err(error) = result {
                status["state"] = json!("needs-attention");
                status["message"] = json!(error);
            }
            inner.publish_setup(&game, &record, status.clone());
            inner.finish_job(&run, &status);
            inner.busy.store(false, Ordering::Release);
            inner.changed();
        }));
        Ok(Some(run_id))
    }
}
