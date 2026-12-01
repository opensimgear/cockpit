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
