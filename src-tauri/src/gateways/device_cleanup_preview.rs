use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const REFERENCES: &str =
    "Used in profiles. Remove its profile assignments before cleaning up this device.";

fn target_text<'a>(target: &'a Value, field: &str) -> Result<&'a str, String> {
    target[field]
        .as_str()
        .filter(|value| !value.is_empty() && value.len() <= 512 && !value.chars().any(char::is_control))
        .ok_or_else(|| format!("Provide an exact cleanup target {field}."))
}

fn shape(target: &Value) -> Result<&str, String> {
    let kind = target_text(target, "kind")?;
    let fields: &[&str] = match kind {
        "controller" => &["kind", "sourceId"],
        "gateway-module" => &["kind", "gatewayId", "moduleId"],
        "remembered" => &["kind", "id"],
        "companion" => &["kind", "companionId"],
        _ => return Err("Choose a supported device cleanup target.".into()),
    };
    let object = target
        .as_object()
        .ok_or("Device cleanup targets must be objects.")?;
    if object.len() != fields.len() || object.keys().any(|field| !fields.contains(&field.as_str())) {
        return Err("Unexpected or missing device cleanup target fields.".into());
    }
    for field in &fields[1..] {
        target_text(target, field)?;
    }
    if kind == "companion" {
        let id = target_text(target, "companionId")?;
        if id.len() > 64
            || !id.as_bytes()[0].is_ascii_alphanumeric()
            || !id
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
        {
            return Err("Provide an exact valid paired companion identity.".into());
        }
    }
    Ok(kind)
}

fn effect(kind: &str, aggregate: bool) -> &'static str {
    match kind {
        "controller" => "Forget this offline controller identity. Saved user bindings are retained.",
        "gateway-module" => "Remove this offline module from the gateway's remembered roster. Firmware and user bindings are retained.",
        "companion" => "Revoke this offline companion installation and its assignments. Saved panels and user bindings are retained; re-pairing is required.",
        _ if aggregate => "Forget this local gateway history and orphaned routes. Independent routes and user bindings are retained.",
        _ => "Forget this local remembered record. Remote storage and user bindings are retained.",
    }
}

fn reviewed(
    target: &Value,
    effect: &str,
    references: Vec<String>,
    mut evidence: Value,
    reason: Option<String>,
) -> Result<Value, String> {
    let reason = reason.or_else(|| (!references.is_empty()).then(|| REFERENCES.into()));
    let bytes = serde_json::to_vec(&json!([target, effect, references, evidence, reason]))
        .map_err(|_| "Cannot encode device cleanup review evidence.")?;
    let hash = format!("sha256:{:x}", Sha256::digest(bytes));
    // Bind exact aggregate graph IDs above, while keeping large batch replies
    // bounded. The dedicated single-gateway preview exposes the full graph.
    if let Some(fields) = evidence.as_object_mut() {
        for (ids, count) in [("removedIds", "removedCount"), ("retainedIds", "retainedCount")] {
            if let Some(value) = fields.remove(ids) {
                fields.insert(count.into(), json!(value.as_array().map_or(0, Vec::len)));
            }
        }
    }
    evidence["reviewHash"] = json!(hash);
    let mut result = json!({"eligible":reason.is_none(),"effect":effect,"profileReferences":references,"evidence":evidence});
    if let Some(reason) = reason {
        result["reason"] = json!(reason);
    }
    Ok(result)
}

impl GatewayManager {
    pub(crate) fn device_cleanup_review(
        &self,
        target: &Value,
        client: &str,
        authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        self.device_cleanup_review_with_revision(target, client, authorization, None)
    }

    pub(super) fn device_cleanup_review_with_revision(
        &self,
        target: &Value,
        client: &str,
        authorization: Option<&McpAuthorization>,
        revision: Option<u64>,
    ) -> Result<Value, String> {
        let kind = shape(target)?;
        if self.closed.load(Ordering::Acquire)
            || !crate::protocol::identifier(client, 16, 80)
            || authorization.is_some_and(|ticket| ticket.client != client)
        {
            return Err("Device cleanup review authorization is unavailable.".into());
        }
        self.check_mcp_authorization(authorization)?;
        let aggregate = kind == "remembered" && target["id"].as_str().unwrap().starts_with("gateway:");
        let effect = effect(kind, aggregate);
        let result = match kind {
            "controller" => self.controller_cleanup_review(target),
            "gateway-module" => self.module_cleanup_review(target),
            "companion" => self.companion_cleanup_review(target, client, authorization),
            _ if aggregate => self
                .gateway_history_preview(target_text(target, "id")?, client, authorization)
                .map(|review| {
                    (
                        cleanup_references(&review["profileReferences"]),
                        json!({"revision":review["revision"],
                    "removedIds":review["removedIds"],"retainedIds":review["retainedIds"]}),
                    )
                }),
            _ => self.remembered_cleanup_review(target, client, authorization),
        };
        match result {
            Ok((references, mut evidence)) => {
                if kind == "remembered" {
                    if let Some(revision) = revision {
                        evidence["revision"] = json!(revision);
                    }
                }
                reviewed(target, effect, references, evidence, None)
            }
            Err(reason) => reviewed(
                target,
                effect,
                vec![],
                json!({}),
                Some(reason.chars().take(512).collect()),
            ),
        }
    }

    pub(super) fn cleanup_profile_references(
        &self,
        sources: impl IntoIterator<Item = String>,
    ) -> Result<Vec<String>, String> {
        let profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
        if !profiles.saved_assignments_available() {
            return Err("Saved profile assignments are unavailable or changed. Recover the library before reviewing cleanup.".into());
        }
        Ok(sources
            .into_iter()
            .flat_map(|source| profiles.saved_profiles_using_source(&source))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }

    fn cleanup_owner(&self, command: &str) -> Result<Value, String> {
        let owner = {
            let session = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
            session.guard_request("claim")?;
            json!(session.status().owner)
        };
        self.games.guard_request(&json!({"command":command}))?;
        Ok(owner)
    }

    fn controller_cleanup_review(&self, target: &Value) -> Result<(Vec<String>, Value), String> {
        let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let owner = self.cleanup_owner("controller_forget")?;
        if self.controllers.visibility_active() {
            return Err("Restore visibility before cleaning up controller identities.".into());
        }
        let source = target_text(target, "sourceId")?;
        let references = self.cleanup_profile_references([source.to_owned()])?;
        let preview = self.controller_identity_evidence(ControllerIdentityEdit::Forget, target)?;
        Ok((
            references,
            json!({"expectedInventoryHash":preview["expectedInventoryHash"],"expectedActiveOwner":owner}),
        ))
    }

    fn module_cleanup_review(&self, target: &Value) -> Result<(Vec<String>, Value), String> {
        let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let owner = self.cleanup_owner("claim")?;
        let preview = self.gateway_module_forget_evidence(
            target_text(target, "gatewayId")?,
            target_text(target, "moduleId")?,
        )?;
        Ok((
            cleanup_references(&preview["profileReferences"]),
            json!({
            "expectedRosterHash":preview["expectedRosterHash"],"expectedActiveOwner":owner}),
        ))
    }

    fn remembered_cleanup_review(
        &self,
        target: &Value,
        client: &str,
        authorization: Option<&McpAuthorization>,
    ) -> Result<(Vec<String>, Value), String> {
        let id = target_text(target, "id")?;
        let preview = self.device_history_preview(id, client, authorization)?;
        let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let memory = self.ui_preferences.read("remembered")?;
        if preview["revision"].as_u64() != Some(memory.revision) {
            return Err("Remembered device history changed. Review cleanup again.".into());
        }
        let row = memory.value["components"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["id"] == id))
            .ok_or("Remembered device history changed. Review cleanup again.")?;
        if row["hidden"] == true {
            return Err("Restore visibility before cleaning up this remembered record.".into());
        }
        let mut sources = BTreeSet::from([
            id.to_owned(),
            id.strip_prefix("resource:").unwrap_or(id).to_owned(),
        ]);
        for target in row["targets"].as_array().unwrap() {
            sources.insert(target["id"].as_str().unwrap().into());
        }
        for evidence in row["evidence"].as_array().unwrap() {
            if let Some(source) = evidence.as_str().unwrap().strip_prefix("binding-source:") {
                sources.insert(source.into());
            }
        }
        Ok((
            self.cleanup_profile_references(sources)?,
            json!({"revision":memory.revision}),
        ))
    }

    fn companion_cleanup_review(
        &self,
        target: &Value,
        client: &str,
        authorization: Option<&McpAuthorization>,
    ) -> Result<(Vec<String>, Value), String> {
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        self.cleanup_owner("companion_revoke")?;
        if let Some(authorization) = authorization {
            self.check_companion_control_authority(authorization, "companion_revoke")?;
        }
        let id = target_text(target, "companionId")?;
        let inventory = self.companion_host.request_external(&json!({
            "command":"companion_inventory","clientId":client
        }))?;
        let host = &inventory["host"];
        let client = host["clients"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["companionId"] == id))
            .ok_or("The paired companion changed or is unavailable. Refresh before cleanup.")?;
        let instances: Vec<_> = host["instances"]
            .as_array()
            .ok_or("Companion assignments are unavailable.")?
            .iter()
            .filter(|row| row["companionId"] == id)
            .collect();
        let usb = inventory["usb"]
            .get("devices")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_else(|| vec![inventory["usb"].clone()]);
        if client["connected"] != false
            || client["online"] == true
            || client["sessionId"].is_string()
            || instances.iter().any(|row| {
                row["connected"] == true
                    || row["armed"] == true
                    || row["profileOwned"] == true
                    || row["sessionId"].is_string()
            })
            || usb
                .iter()
                .any(|row| row["connected"] == true && row["device"]["companionId"] == id)
        {
            return Err(
                "Disconnect and release the companion before cleaning up its installation.".into(),
            );
        }
        let instance_ids = instances
            .iter()
            .map(|row| {
                row["instanceId"]
                    .as_str()
                    .ok_or("Companion assignment identity is unavailable.")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let sources = self
            .profile_resources
            .companion_cleanup_source_ids(id, &instance_ids)?;
        let references = self.cleanup_profile_references(sources)?;
        let token = host["snapshotToken"]
            .as_str()
            .ok_or("Companion host snapshot is unavailable.")?;
        let plan = self.companion_host.revocation_preview(id, token)?;
        if !plan.is_offline() {
            return Err(
                "Disconnect and release the companion before cleaning up its installation.".into(),
            );
        }
        Ok((
            references,
            json!({"expectedHostToken":token,"revision":plan.revision()}),
        ))
    }
}

fn cleanup_references(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    const CLIENT: &str = "native-cleanup-review";
    fn bind(manager: &GatewayManager, source: &str) -> String {
        let mut profiles = manager.profiles.lock().unwrap();
        let created = profiles
            .request(&json!({"command":"profile_create","name":"Cleanup references"}))
            .unwrap();
        let mut document = created["document"].clone();
        document["resources"] =
            json!([{"id":"control","name":"Panel","kind":"device","required":true,"ports":[]}]);
        let saved = profiles
            .request(&json!({"command":"profile_save","document":document,"expectedRevision":1}))
            .unwrap();
        let id = saved["document"]["id"].as_str().unwrap();
        profiles
            .request(
                &json!({"command":"profile_assignments_save","id":id,"expectedRevision":2,
            "assignments":[{"resourceId":"control","sourceId":source,"ports":[]}]}),
            )
            .unwrap();
        id.into()
    }
    fn remembered() -> Value {
        json!({"id":"resource:panel","name":"Panel","type":"controller","role":"","presence":"offline",
            "hidden":false,"enabled":null,"owner":null,"capture":"unknown","status":"Disconnected",
            "diagnostics":[],"connections":[],"targets":[],"evidence":["binding-source:panel-source"],"references":[],
            "firstSeen":1,"lastSeen":2,"observedAt":2,"provider":"controllers","stale":true,
            "forget":{"allowed":true,"reason":"","effect":"Local history"}})
    }

    #[test]
    fn cleanup_controller_review_blocks_online_and_referenced_targets_without_removing_identity() {
        let root = crate::test_directory();
        let (manager, offline, online) =
            GatewayManager::mcp_test_manager_with_reassignment(root.path().join("controllers.json"));
        let target = json!({"kind":"controller","sourceId":offline});
        let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
        assert_eq!(review["eligible"], true, "{review}");
        assert!(review["evidence"]["expectedInventoryHash"].is_string());
        assert_eq!(
            manager.device_cleanup_review(&target, CLIENT, None).unwrap(),
            review
        );
        let profile = bind(&manager, &offline);
        let referenced = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
        assert_eq!(referenced["eligible"], false);
        assert_eq!(referenced["profileReferences"], json!([profile]));
        assert_ne!(
            referenced["evidence"]["reviewHash"],
            review["evidence"]["reviewHash"]
        );
        let connected = manager
            .device_cleanup_review(&json!({"kind":"controller","sourceId":online}), CLIENT, None)
            .unwrap();
        assert_eq!(connected["eligible"], false);
        assert!(connected["reason"].as_str().unwrap().contains("Disconnect"));
        assert!(manager
            .controllers
            .request(&json!({"command":"controller_forget_preview","sourceId":offline}))
            .is_ok());
        manager.shutdown();
    }

    #[test]
    fn cleanup_native_module_and_remembered_reviews_use_real_effect_evidence_and_references() {
        let (manager, state, writes) = GatewayManager::mcp_test_manager_with_gateway_module_forget();
        let module = json!({"kind":"gateway-module","gatewayId":"stm32:1234567890abcdefabcdef12",
            "moduleId":"1234567890abcdef1234567890abcdef"});
        assert_eq!(
            manager.device_cleanup_review(&module, CLIENT, None).unwrap()["eligible"],
            true
        );
        state.lock().unwrap()["online"] = json!(true);
        assert_eq!(
            manager.device_cleanup_review(&module, CLIENT, None).unwrap()["eligible"],
            false
        );
        assert_eq!(writes.load(Ordering::SeqCst), 0);
        manager
            .ui_preferences
            .write(
                "remembered",
                0,
                json!({"components":[remembered()],"forgotten":{}}),
            )
            .unwrap();
        let target = json!({"kind":"remembered","id":"resource:panel"});
        let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
        assert_eq!(review["eligible"], true);
        assert_eq!(review["evidence"]["revision"], 1);
        let profile = bind(&manager, "panel-source");
        let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
        assert_eq!(review["eligible"], false);
        assert_eq!(review["profileReferences"], json!([profile]));
        assert_eq!(manager.ui_preferences.read("remembered").unwrap().revision, 1);
        manager.shutdown();
    }

    #[test]
    fn cleanup_companion_review_is_offline_reference_aware_and_credential_free() {
        let (manager, companion) = GatewayManager::mcp_test_manager_with_paired_companion();
        let hub = manager.companion_host.hub().unwrap();
        hub.disconnect_connection("pairing-approval-connection", hub.now_ms());
        let target = json!({"kind":"companion","companionId":companion});
        let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
        assert_eq!(review["eligible"], true, "{review}");
        assert!(review["evidence"]["expectedHostToken"].is_string());
        assert!(!review.to_string().contains("credential"));
        let profile = bind(&manager, &companion);
        let review = manager.device_cleanup_review(&target, CLIENT, None).unwrap();
        assert_eq!(review["eligible"], false);
        assert_eq!(review["profileReferences"], json!([profile]));
        let sources = manager
            .profile_resources
            .companion_cleanup_source_ids(&companion, &["assigned-panel"])
            .unwrap();
        assert!(sources.contains(&"assigned-panel".into()));
        assert!(sources.contains(&format!("companion-instance:assigned-panel")));
        manager.shutdown();
    }

    #[test]
    fn cleanup_review_bounds_aggregate_output_and_rejects_malformed_or_unauthorized_targets() {
        let target = json!({"kind":"remembered","id":"gateway:one"});
        let review=reviewed(&target,"Local history",vec![],json!({"revision":4,"removedIds":["gateway:one","module:one"],"retainedIds":["resource:two"]}),None).unwrap();
        assert_eq!(review["evidence"]["removedCount"], 2);
        assert_eq!(review["evidence"]["retainedCount"], 1);
        assert!(review["evidence"].get("removedIds").is_none());
        let manager = GatewayManager::mcp_test_manager();
        for target in [
            json!({"kind":"unknown"}),
            json!({"kind":"controller","sourceId":"one","extra":true}),
            json!({"kind":"companion","companionId":"bad.id"}),
            json!({"kind":"remembered","id":""}),
        ] {
            assert!(manager.device_cleanup_review(&target, CLIENT, None).is_err());
        }
        assert!(manager
            .device_cleanup_review(&json!({"kind":"controller","sourceId":"one"}), "bad", None)
            .is_err());
        assert_eq!(cleanup_references(&json!(["b", "a", "b"])), vec!["a", "b"]);
        manager.shutdown();
    }
}
