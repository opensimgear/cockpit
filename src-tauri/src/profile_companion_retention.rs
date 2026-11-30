//! Native saved-profile references fence operator publication compaction.
use super::*;
use std::collections::BTreeSet;

fn digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn with_saved_references<T>(
    profiles: &Mutex<osg_profiles::service::Service>,
    request: &Value,
    prune: impl FnOnce(&Value) -> Result<T, String>,
) -> Result<T, String> {
    let supplied = request["companion"]["hashes"]
        .as_array()
        .filter(|hashes| hashes.len() <= 100)
        .ok_or("Companion pruning requires at most 100 explicit retention hashes.")?;
    let mut hashes = BTreeSet::new();
    for value in supplied {
        let hash = value
            .as_str()
            .filter(|hash| digest(hash))
            .ok_or("Invalid companion retention hash.")?;
        hashes.insert(hash.to_owned());
    }
    // Profile Save/Delete cannot change the reference set between capture and
    // the native Hub's prune. The Hub separately retains assignments, active
    // sessions and profile ownership baselines.
    let profiles = profiles.lock().unwrap_or_else(|poison| poison.into_inner());
    let references = profiles.companion_references()?;
    hashes.extend(
        references["hashes"]
            .as_array()
            .ok_or("Native saved companion references are unavailable.")?
            .iter()
            .map(|hash| {
                hash.as_str()
                    .expect("validated native publication hash")
                    .to_owned()
            }),
    );
    if hashes.len() > 100 {
        return Err("Saved profiles retain more publications than the bounded prune operation can carry. Preserve them; remove unused saved references before compacting.".into());
    }
    let mut protected = request.clone();
    protected["companion"]["hashes"] = json!(hashes);
    let result = prune(&protected);
    drop(profiles);
    result
}

impl GatewayManager {
    pub(super) fn companion_request(&self, request: &Value) -> Result<Value, String> {
        if request["command"] != "companion_prune" {
            return self.companion_host.request(request);
        }
        with_saved_references(&self.profiles, request, |protected| {
            self.companion_host.request(protected)
        })
    }

    pub(crate) fn mcp_companion_prune_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<osg_companion_service::CompanionPrune, String> {
        validate_prune_request(request, authorization)?;
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_prune_authority(request, authorization)?;
        with_saved_references(&self.profiles, request, |protected| {
            self.companion_host.companion_prune_preview(protected)
        })
    }

    pub(crate) fn mcp_approved_companion_prune(
        &self,
        plan: osg_companion_service::CompanionPrune,
        request: &Value,
        authorization: McpAuthorization,
    ) -> Value {
        let result: Result<Value, String> = (|| {
            validate_prune_request(request, &authorization)?;
            if plan.requester() != authorization.client {
                return Err("MCP authorization does not match the companion prune requester.".into());
            }
            let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
            let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
            let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            self.check_prune_authority(request, &authorization)?;
            with_saved_references(&self.profiles, request, |protected| {
                self.companion_host.companion_prune_admitted(&plan, protected, || {
                    self.check_mcp_authorization(Some(&authorization))
                })
            })
        })();
        match result {
            Ok(receipt) => json!({"ok":true,"state":{"companions":self.companion_host.companion_prune_state(receipt)}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn check_prune_authority(&self, request: &Value, authorization: &McpAuthorization) -> Result<(), String> {
        if authorization.epoch.is_none() {
            return Err("Companion prune requires registered MCP authorization.".into());
        }
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit closed before companion prune.".into());
        }
        self.check_mcp_authorization(Some(authorization))?;
        self.games.guard_request(request)
    }

    #[cfg(test)]
    pub(crate) fn mcp_test_manager_with_companion_prune() -> (Self, osg_companion_service::Hub, String) {
        let mut manager = Self::mcp_test_manager();
        let provider = Arc::new(osg_mapping_host::companions::CompanionProvider::new(Arc::new(|| 1)));
        let hub = osg_companion_service::Hub::new("prune-approval-host".into(), provider.clone());
        let mut publication: Value = serde_json::from_str(include_str!(
            "../../crates/companion-service/tests/fixtures/compiled-toggle-publication.json"
        )).unwrap();
        publication["command"] = json!("companion_publish");
        let saved = hub.command(&publication).unwrap();
        let hash = saved["publicationHash"].as_str().unwrap().to_owned();
        manager.companion_host = Arc::new(crate::companion_host::Runtime::with_profile_metadata(
            hub.clone(), provider, crate::test_directory().keep(),
        ));
        (manager, hub, hash)
    }
}

fn validate_prune_request(request: &Value, authorization: &McpAuthorization) -> Result<(), String> {
    if request["command"] != "companion_prune"
        || request["clientId"].as_str() != Some(authorization.client.as_str())
    {
        return Err("MCP authorization does not match the companion prune request.".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "profile_companion_retention_tests.rs"]
mod tests;
