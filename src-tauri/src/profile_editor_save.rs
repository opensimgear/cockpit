//! A durable editor save can replace its own active run. Persistence succeeds
//! independently of activation; slow native preparation never delays Stop.
use super::*;
use crate::profile_session::{Candidate, RunOwner, State};
use std::sync::PoisonError;

fn saved_game_context(document: &osg_profiles::ProfileDocument) -> Option<String> {
    document
        .eligibility
        .game_ids
        .first()
        .filter(|id| osg_profiles::activation::valid_game_id(id))
        .cloned()
}

#[cfg(test)]
#[path = "profile_resources/save_tests.rs"]
mod resource_tests;

#[cfg(test)]
#[path = "profile_editor_admission_tests.rs"]
mod admission_tests;

impl GatewayManager {
    fn active_editor_owner(&self, request: &Value) -> Option<RunOwner> {
        let session = self.profile_session.lock().unwrap_or_else(PoisonError::into_inner);
        let status = session.status();
        status.owner.as_ref().filter(|owner| {
            matches!(status.state, State::Running | State::Degraded)
                && request["document"]["id"] == owner.profile_id
        }).cloned()
    }

    /// UI and MCP writes share the same retained-inventory check. Offline
    /// resources are valid configuration; deleted or mismatched identities are not.
    pub(super) fn validate_profile_save_request(&self, request: &Value) -> Result<(), String> {
        let document = if let Some(value) = request.get("document") {
            osg_profiles::ProfileDocument::parse_draft(
                &serde_json::to_vec(value).map_err(|error| error.to_string())?,
            )?
        } else {
            let id = request["id"].as_str().ok_or("Choose a saved profile.")?;
            self.profiles
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .compile_source(id)?
                .0
        };
        let assignments = if let Some(value) = request.get("assignments") {
            serde_json::from_value::<Vec<osg_profiles::store::LocalAssignment>>(value.clone())
                .map_err(|error| format!("Invalid local assignments: {error}"))?
        } else {
            self.profiles
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .compile_source(&document.id)?
                .1
        };
        self.profile_resources
            .validate_profile_save(&document, &assignments)
    }
    /// Save an exact AI draft through the shared atomic store transaction.
    /// Changed panel references require another preview, rather than silently
    /// substituting a publication during persistence. UI editor Save still
    /// normalizes references and retains its existing runtime behavior.
    pub(super) fn save_profile_draft(&self, request: &Value) -> Result<Value, String> {
        self.validate_profile_save_request(request)?;
        let normalized = self.normalize_editor_panels(request)?;
        if normalized["document"] != request["document"] {
            return Err("Companion panel references changed since this draft was prepared. Refresh the panel metadata and prepare this change again.".into());
        }
        let mut response = Self::activity_profile_mutation(
            &mut self.profiles.lock().unwrap_or_else(PoisonError::into_inner),
            request,
        )?;
        self.decorate_profile_session(&mut response);
        response["saveApplication"] = json!({"state":"saved","error":null});
        Ok(response)
    }

    pub(super) fn save_profile_editor(
        &self,
        request: &Value,
        arrival: Option<u64>,
        authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        let expected_owner = request.get("expectedActiveOwner")
            .map(|value| serde_json::from_value::<Option<RunOwner>>(value.clone()))
            .transpose()
            .map_err(|_| "Provide the exact observed active owner or null.")?;
        // A shared guard keeps the target inactive through persistence while
        // admitting debug input for the current run. Recheck an active target
        // after switching to the exclusive guard used for replacement.
        let (mut response, owner, candidate) = {
            let admission = self.profile_admission.read().unwrap_or_else(PoisonError::into_inner);
            let (_shared, _exclusive, owner) = if self.active_editor_owner(request).is_some() {
                drop(admission);
                let exclusive = self.profile_admission.write().unwrap_or_else(PoisonError::into_inner);
                (None, Some(exclusive), self.active_editor_owner(request))
            } else {
                (Some(admission), None, None)
            };
            self.check_mcp_authorization(authorization)?;
            if let Some(expected) = &expected_owner {
                self.profile_session.lock().unwrap_or_else(PoisonError::into_inner)
                    .check_expected_owner(expected)?;
            }
            let mut normalized = self.normalize_editor_panels(request)?;
            if expected_owner.is_some() {
                normalized.as_object_mut().unwrap().remove("expectedActiveOwner");
            }
            let request = &normalized;
            self.validate_profile_save_request(request)?;
            let mut profiles = self.profiles.lock().unwrap_or_else(PoisonError::into_inner);
            // Capture both revisions under the actual persistence lock, before
            // slow preparation yields to newer saves and emergency controls.
            let response = Self::activity_profile_mutation(&mut profiles, request)?;
            let candidate = owner
                .as_ref()
                .map(|owner| {
                    let (document, assignments, read_only, virtual_slots) =
                        profiles.compile_virtual_source(&owner.profile_id)?;
                    let game_id = saved_game_context(&document);
                    Ok::<_, String>(Candidate {
                        virtual_slots,
                        document,
                        assignments,
                        read_only,
                        game_id,
                        launch_preparation: false,
                        admission_epoch: arrival,
                        stage: None,
                    })
                })
                .transpose();
            (response, owner, candidate)
        };
        let application = match owner {
            None => json!({"state":"inactive","error":null}),
            Some(owner) => {
                let result = candidate
                    .and_then(|candidate| {
                        candidate.ok_or_else(|| {
                            "The saved profile is missing its active candidate.".to_owned()
                        })
                    })
                    .and_then(|candidate| self.apply_saved_editor(candidate, &owner, arrival, authorization));
                match result {
                    Ok(()) => json!({"state":"applied","error":null}),
                    Err(error) => {
                        json!({"state":"failed","error":format!("Profile saved, but its changes could not be applied to the active profile: {error}")})
                    }
                }
            }
        };
        self.decorate_profile_session(&mut response);
        response["saveApplication"] = application;
        Ok(response)
    }

    pub(super) fn apply_saved_editor(
        &self,
        mut candidate: Candidate,
        previous: &RunOwner,
        arrival: Option<u64>,
        authorization: Option<&McpAuthorization>,
    ) -> Result<(), String> {
        let epoch = arrival
            .filter(|epoch| *epoch == self.profile_admission_epoch.load(Ordering::Acquire))
            .ok_or("Applying the saved changes was cancelled by a newer profile control.")?;
        if candidate.game_id.as_ref().is_some_and(|game| {
            !candidate.document.eligibility.game_ids.is_empty()
                && !candidate.document.eligibility.game_ids.contains(game)
        }) {
            return Err("The saved profile is not eligible for its active game context.".into());
        }
        if candidate.read_only {
            return Err("Repair profile storage before applying its saved changes.".into());
        }
        self.profile_session
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .check_apply()?;
        let activation_id = self.start_native_profile_activation(
            &candidate.document.id,
            epoch,
            "saved-changes",
            candidate.game_id.as_deref(),
        )?;
        self.capture_profile_activation_id(
            &activation_id,
            &candidate.document,
            &candidate.assignments,
        );
        let result = (|| {
            // The outgoing native run keeps receiving health renewals throughout
            // slow read-only preparation. Emergency controls hold neither lock.
            candidate.stage = Some(self.prepare_profile_at(&candidate, epoch)?);
            let _admission = self
                .profile_admission
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            let _game = self
                .game_admission
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            self.check_mcp_authorization(authorization)?;
            if self.closed.load(Ordering::Acquire)
                || self.profile_admission_epoch.load(Ordering::Acquire) != epoch
            {
                return Err("Applying the saved changes was cancelled by deactivation, recovery or a newer profile control.".into());
            }
            self.guard_retired_recovery()?;
            let (document, assignments, read_only, virtual_slots) = self
                .profiles
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .compile_virtual_source(&previous.profile_id)?;
            let game_id = saved_game_context(&document);
            let saved = Candidate {
                virtual_slots,
                document,
                assignments,
                read_only,
                game_id,
                launch_preparation: false,
                admission_epoch: Some(epoch),
                stage: None,
            };
            candidate
                .stage
                .as_ref()
                .ok_or("Fresh native preparation is missing.")?
                .validate(&saved)?;
            // Health can retire a run without an operator epoch change. Check its
            // exact owner under the same coordinator lock that performs takeover.
            let mut coordinator = self
                .profile_session
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if coordinator.status().owner.as_ref() != Some(previous) {
                return Err(
                    "The active profile changed while these saved changes were preparing.".into(),
                );
            }
            // Keep the selected profile, Manual/Automatic mode and rule reconciler
            // unchanged. Only this exact active run is replaced.
            coordinator.apply(candidate)?;
            self.commit_profile_apply(&mut coordinator, epoch);
            Ok(())
        })();
        self.finish_profile_activation(
            &activation_id,
            &match &result {
                Ok(()) => json!({"ok":true}),
                Err(error) => json!({"ok":false,"error":error}),
            },
        );
        result
    }
}
