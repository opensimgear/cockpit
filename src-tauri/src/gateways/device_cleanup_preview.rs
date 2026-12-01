use super::*;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const REFERENCES: &str =
    "Used in profiles. Remove its profile assignments before cleaning up this device.";

pub(crate) fn strip_gateway_cleanup_proof(evidence: &mut Value) {
    if let Some(fields) = evidence.as_object_mut() {
        for field in ["batchContextHash", "batchTargetHash", "batchRoster"] {
            fields.remove(field);
        }
    }
}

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

pub(super) fn project_approved_cleanup_review(
    target: &Value,
    current: &Value,
    approved: &Value,
    advanced_fields: &[&str],
) -> Result<Value, String> {
    let effect = current["effect"]
        .as_str()
        .ok_or("Cleanup effect is unavailable.")?;
    let mut evidence = current["evidence"].clone();
    for field in advanced_fields {
        evidence[*field] = approved
            .get(*field)
            .ok_or("Approved cleanup evidence is unavailable.")?
            .clone();
    }
    evidence
        .as_object_mut()
        .ok_or("Cleanup evidence is unavailable.")?
        .remove("reviewHash");
    reviewed(
        target,
        effect,
        cleanup_references(&current["profileReferences"]),
        evidence,
        current["reason"].as_str().map(str::to_owned),
    )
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
                "expectedRosterHash":preview["expectedRosterHash"],"expectedActiveOwner":owner,
                "batchContextHash":preview["batchContextHash"],"batchTargetHash":preview["batchTargetHash"],
                "batchRoster":preview["batchRoster"],
            }),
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
#[path = "device_cleanup_preview_tests.rs"]
mod tests;
