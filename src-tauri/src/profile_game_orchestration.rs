//! Launch choices are derived from saved profile contexts. A context is only a
//! candidate; the native watcher still supplies every live process proof.
use super::*;
use osg_profiles::activation::GameIdentity;
use sha2::{Digest, Sha256};
#[path = "profile_game_orchestration_runtime.rs"]
mod runtime;

#[derive(Clone, Debug, PartialEq, Eq)]
struct LaunchIntent {
    profile_id: String,
    game_id: Option<String>,
}
fn context_profiles<'a>(
    game: &str,
    profiles: &'a [osg_profiles::ProfileDocument],
) -> Vec<&'a osg_profiles::ProfileDocument> {
    let mut matches = profiles
        .iter()
        .filter(|profile| profile.eligibility.game_ids.iter().any(|id| id == game))
        .collect::<Vec<_>>();
    matches.sort_by(|a, b| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then(a.id.cmp(&b.id))
    });
    matches
}
pub(super) fn context_choice<'a>(
    settings: &Settings,
    game: &str,
    profiles: &'a [osg_profiles::ProfileDocument],
    explicit: Option<&str>,
) -> Result<Option<&'a osg_profiles::ProfileDocument>, String> {
    let matches = context_profiles(game, profiles);
    if let Some(id) = explicit {
        return matches
            .into_iter()
            .find(|profile| profile.id == id)
            .map(Some)
            .ok_or_else(|| {
                "The selected profile no longer matches this game's saved context. Choose again."
                    .into()
            });
    }
    if let Some(id) = settings.preferred_profiles.get(game) {
        if let Some(profile) = matches.iter().find(|profile| profile.id == *id) {
            return Ok(Some(*profile));
        }
    }
    match matches.as_slice() {
        [] => Ok(None),
        [profile] => Ok(Some(*profile)),
        _ => Err("Several profiles match this game. Choose a profile before launching, or remember a choice in game settings.".into()),
    }
}

pub(super) fn automatic_candidates(
    settings: &crate::profile_automatic_store::Settings,
    observed: &[osg_profiles::activation::VerifiedGame],
    profiles: &[osg_profiles::ProfileDocument],
) -> Result<Vec<osg_profiles::activation::Rule>, String> {
    let mut candidates = Vec::new();
    for game in observed {
        if let Some(rule) = settings
            .rules
            .iter()
            .find(|rule| rule.identity.game_id == game.identity.game_id)
        {
            // Explicit rules are authoritative; disabled or stale identities
            // cannot fall through to a saved profile context.
            if rule.enabled && rule.identity == game.identity {
                candidates.push(rule.clone());
            }
            continue;
        }

        if let Some(profile) = context_choice(settings, &game.identity.game_id, profiles, None)? {
            candidates.push(osg_profiles::activation::Rule {
                identity: game.identity.clone(),
                profile_id: profile.id.clone(),
                priority: 0,
                enabled: true,
            });
        }
    }
    Ok(candidates)
}

fn launch_intent(
    settings: &Settings,
    requested: &GameIdentity,
    profiles: &[osg_profiles::ProfileDocument],
    explicit: Option<&str>,
) -> Result<LaunchIntent, String> {
    settings.validate()?;
    requested.validate()?;
    let selected = context_choice(settings, &requested.game_id, profiles, explicit)?;
    if selected.is_none()
        && !profiles
            .iter()
            .any(|profile| profile.id == osg_profiles::DEFAULT_PROFILE_ID)
    {
        return Err("The built-in fallback profile is unavailable.".into());
    }
    Ok(LaunchIntent {
        profile_id: selected
            .map(|profile| profile.id.as_str())
            .unwrap_or(osg_profiles::DEFAULT_PROFILE_ID)
            .into(),
        game_id: selected.map(|_| requested.game_id.clone()),
    })
}

fn candidates_hash(
    game: &Value,
    matches: &[&osg_profiles::ProfileDocument],
    preferred: Option<&String>,
    fallback_revision: Option<u64>,
) -> String {
    let profiles = matches
        .iter()
        .map(|profile| (&profile.id, profile.revision))
        .collect::<Vec<_>>();
    // Include only launch inputs, not artwork, tags or live process state.
    let snapshot = json!({
        "gameId":game["id"],
        "installationId":game["selectedInstallationId"],
        "installPath":game["installPath"],
        "executable":game["executable"],
        "launchSupported":game["launchSupported"],
        "profiles":profiles,
        "preferredProfileId":preferred,
        "fallbackRevision":fallback_revision,
    });
    format!("sha256:{:x}", Sha256::digest(snapshot.to_string()))
}

fn remembered_choice<'a>(
    settings: &'a Settings,
    game_id: &str,
    matches: &[&osg_profiles::ProfileDocument],
) -> Option<&'a String> {
    settings.preferred_profiles.get(game_id)
        .filter(|id| matches.iter().any(|profile| profile.id == **id))
}

fn choice_snapshot_hash(
    game: &Value,
    documents: &[osg_profiles::ProfileDocument],
    matches: &[&osg_profiles::ProfileDocument],
    preferred: Option<&String>,
) -> String {
    let fallback_revision = documents.iter()
        .find(|profile| matches.is_empty() && profile.id == osg_profiles::DEFAULT_PROFILE_ID)
        .map(|profile| profile.revision);
    candidates_hash(game, matches, preferred, fallback_revision)
}

fn launch_choices_hash(
    game: &Value,
    game_id: &str,
    settings: &Settings,
    documents: &[osg_profiles::ProfileDocument],
) -> String {
    let matches = context_profiles(game_id, documents);
    let preferred = remembered_choice(settings, game_id, &matches);
    choice_snapshot_hash(game, documents, &matches, preferred)
}

impl GatewayManager {
    pub(crate) fn mcp_game_launch_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<(u64, String), String> {
        let game_id = request["gameId"].as_str().ok_or("Choose a registered game.")?;
        let observed_owner = request.get("expectedActiveOwner").ok_or("Provide the observed active owner.")?;
        let owner = serde_json::from_value::<Option<crate::profile_session::RunOwner>>(observed_owner.clone())
            .map_err(|_| "Provide the observed active owner.")?;
        let expected = request["expectedCandidatesHash"].as_str().ok_or("Provide the native game profile choices hash.")?;
        let explicit = request["profileId"].as_str();
        let remember = request["rememberChoice"] == true;
        if remember && explicit.is_none() {
            return Err("Choose a matching profile before remembering a launch choice.".into());
        }
        let requested = self.games.profile_activation_identity(game_id)?;
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_mcp_authorization(Some(authorization))?;
        let game = self.games.registered_profile_game(game_id)?;
        let (settings, _, _) = self.profile_automatic.config();
        let documents = self.context_documents()?;
        if game["executable"] != requested.executable
            || launch_choices_hash(&game, game_id, &settings, &documents) != expected
        {
            return Err("The game profile choices changed. Read them again before launching.".into());
        }
        {
            let coordinator = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
            coordinator.check_expected_owner(&owner)?;
            coordinator.check_apply()?;
        }
        let intent = launch_intent(&settings, &requested, &documents, explicit)?;
        let profile = documents.iter().find(|profile| profile.id == intent.profile_id)
            .ok_or("The selected saved profile is unavailable.")?;
        let label = |value: &str| value.chars().filter(|ch| !ch.is_control()).take(120).collect::<String>();
        let game_name = label(game["name"].as_str().unwrap_or(game_id));
        let profile_name = label(&profile.name);
        let current = owner.as_ref().map(|owner| {
            documents.iter().find(|profile| profile.id == owner.profile_id)
                .map_or_else(|| owner.profile_id.clone(), |profile| label(&profile.name))
        }).unwrap_or_else(|| "None".into());
        let remember_label = if remember { "Yes" } else { "No" };
        Ok((profile.revision, format!(
            "Game {game_name}\nExecutable {}\nProfile {profile_name}\nActive profile {current}\nRemember choice {remember_label}",
            requested.executable,
        )))
    }

    pub(super) fn context_documents(&self) -> Result<Vec<osg_profiles::ProfileDocument>, String> {
        Ok(self
            .profiles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .saved_documents()
            .to_vec())
    }
    pub(crate) fn game_candidate_request(&self, request: &Value) -> Result<Value, String> {
        let command = request["command"]
            .as_str()
            .ok_or("Choose a game profile operation.")?;
        let fields: &[&str] = match command {
            "profile_game_candidates" | "profile_game_preference_remove" => &["gameId"],
            "profile_game_preference_save" => &["gameId", "profileId"],
            _ => return Err("Unknown game profile choice operation.".into()),
        };
        if request
            .as_object()
            .ok_or("Game profile choice requires an object.")?
            .keys()
            .any(|key| key != "command" && !fields.contains(&key.as_str()))
        {
            return Err("Unknown field in game profile choice request.".into());
        }
        let game = request["gameId"]
            .as_str()
            .filter(|id| osg_profiles::activation::valid_game_id(id))
            .ok_or("Choose a valid game context.")?;
        let registered = (command != "profile_game_preference_remove")
            .then(|| self.games.registered_profile_game(game))
            .transpose()?;
        let documents = self.context_documents()?;
        let matches = context_profiles(game, &documents);
        if command == "profile_game_preference_save" {
            let id = request["profileId"]
                .as_str()
                .ok_or("Choose a matching saved profile.")?;
            if !matches.iter().any(|profile| profile.id == id) {
                return Err("Choose a profile with this saved game context.".into());
            }
            self.profile_automatic.change(|settings| {
                settings.preferred_profiles.insert(game.into(), id.into());
                Ok(())
            })?;
        } else if command == "profile_game_preference_remove" {
            self.profile_automatic.change(|settings| {
                settings.preferred_profiles.remove(game);
                Ok(())
            })?;
        }
        let (settings, _, _) = self.profile_automatic.config();
        let preferred = remembered_choice(&settings, game, &matches);
        let mut listed = self
            .profiles
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .request(&json!({"command":"profile_list"}))?;
        let summaries = listed["profiles"]
            .as_array_mut()
            .ok_or("The saved profile list is unavailable.")?;
        summaries.retain(|summary| matches.iter().any(|profile| summary["id"] == profile.id));
        summaries.sort_by(|a, b| {
            a["name"]
                .as_str()
                .unwrap_or("")
                .to_lowercase()
                .cmp(&b["name"].as_str().unwrap_or("").to_lowercase())
                .then(a["id"].as_str().cmp(&b["id"].as_str()))
        });
        let mut response = json!({"gameId":game,"profiles":summaries,"preferredProfileId":preferred});
        if let Some(registered) = registered.as_ref().filter(|_| command == "profile_game_candidates") {
            response["candidatesHash"] = json!(choice_snapshot_hash(registered, &documents, &matches, preferred));
        }
        Ok(response)
    }
}

#[cfg(test)]
#[path = "profile_game_orchestration_tests.rs"]
mod tests;
