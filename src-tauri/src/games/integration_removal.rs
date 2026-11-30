use super::*;

pub(crate) type IntegrationRemovalAdmission = Arc<
    dyn Fn(bool, &mut dyn FnMut() -> Result<(), String>) -> Result<(), String> + Send + Sync,
>;
pub(crate) type IntegrationRemovalRecheck = Arc<dyn Fn() -> Result<(), String> + Send + Sync>;

#[derive(Clone)]
pub(crate) struct IntegrationRemovalPlan {
    pub(crate) library_revision: u64,
    pub(crate) summary: String,
    game: Value,
    user_folder: Option<Value>,
    setup: crate::game_integration_setup::RemovalApproval,
}

impl IntegrationRemovalPlan {
    pub(crate) fn queues_job(&self) -> bool { self.setup.queues_job() }
}

impl GamesRuntime {
    pub(crate) fn integration_removal_preview(&self, request: &Value) -> Result<IntegrationRemovalPlan, String> {
        self.inner.guard_installation_metadata()?;
        let id = game_id(&request["gameId"])?;
        let (game, library_revision) = {
            let settings = self.inner.settings.lock().unwrap_or_else(|p| p.into_inner());
            let game = settings.catalogue.iter().find(|game| game["id"] == id).cloned()
                .ok_or("Choose a current game installation.")?;
            (game, settings.saved.revision)
        };
        let setup = self.inner.setup.removal_preview(request, &game, self.inner.platform.clone())?;
        let name = game["name"].as_str().unwrap_or(id).chars()
            .map(|character| if character.is_control() { ' ' } else { character }).collect::<String>();
        let summary = format!("Remove integration for {name}\n{}", setup.target_summary());
        Ok(IntegrationRemovalPlan { library_revision, summary, game, setup, user_folder: request.get("userFolder").cloned() })
    }

    pub(crate) fn remove_integration_approved(
        &self, request: &Value, plan: IntegrationRemovalPlan, admit: IntegrationRemovalAdmission,
        recheck: IntegrationRemovalRecheck,
    ) -> Result<Option<String>, String> {
        self.inner.guard_installation_metadata()?;
        if request["gameId"] != plan.game["id"] || request.get("userFolder") != plan.user_folder.as_ref() {
            return Err("The approved integration target changed. Request a new approval.".into());
        }
        let inner = self.inner.clone();
        let expected_game = plan.game.clone();
        let revision = plan.library_revision;
        let guarded: IntegrationRemovalAdmission = Arc::new(move |worker, commit| {
            admit(worker, &mut || {
                let settings = inner.settings.lock().unwrap_or_else(|p| p.into_inner());
                if inner.closed.load(Ordering::Acquire) || settings.saved.revision != revision
                    || !settings.catalogue.iter().any(|game| game == &expected_game)
                {
                    return Err("The approved game library revision changed. Request a new approval.".into());
                }
                if !worker { drop(settings); }
                commit()
            })
        });
        {
            let settings = self.inner.settings.lock().unwrap_or_else(|p| p.into_inner());
            if settings.saved.revision != revision || !settings.catalogue.iter().any(|game| game == &plan.game) {
                return Err("The approved game library revision changed. Request a new approval.".into());
            }
        }
        let result = self.inner.setup.remove_approved(&plan.game, plan.setup, self.inner.platform.clone(), guarded, recheck);
        if result.is_ok() { self.inner.refresh_game_contexts(true); }
        result
    }
}
