use super::device_cleanup_preview::project_approved_cleanup_review;
use super::*;
use std::collections::BTreeSet;

/// Private to one approved batch. A native CAS receipt is the only way the
/// remembered revision may advance without another user review.
#[derive(Default)]
pub(crate) struct CleanupExecution {
    remembered: Option<(u64, u64)>,
    remembered_changed: bool,
    companion: Option<CompanionAdvance>,
    forgotten_gateway_modules: BTreeMap<String, Vec<String>>,
}

struct CompanionAdvance {
    approved_token: String,
    successor: String,
}

impl GatewayManager {
    pub(crate) fn mcp_approved_device_cleanup_target(
        self: &Arc<Self>,
        reviewed: &Value,
        expected_owner: &Value,
        client: &str,
        authorization: McpAuthorization,
        context: &mut CleanupExecution,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            if authorization.client != client || reviewed["eligible"] != true {
                return Err("The cleanup target was not approved as eligible.".into());
            }
            self.check_mcp_authorization(Some(&authorization))?;
            self.cleanup_execution_owner(expected_owner)?;
            let target = &reviewed["target"];
            let remembered = target["kind"] == "remembered";
            let revision = if remembered {
                if context.remembered_changed {
                    return Err(
                        "Remembered history changed after the preceding removal. Review cleanup again."
                            .into(),
                    );
                }
                let original = reviewed["evidence"]["revision"]
                    .as_u64()
                    .ok_or("The reviewed remembered revision is unavailable.")?;
                let current = self.ui_preferences.read("remembered")?.revision;
                match context.remembered {
                    Some((baseline, latest)) if baseline == original && latest == current => {}
                    None if original == current => {}
                    _ => return Err(
                        "Remembered history changed outside this approved batch. Review cleanup again."
                            .into(),
                    ),
                }
                Some((original, current))
            } else {
                None
            };
            let fresh = self.device_cleanup_review_with_revision(
                target,
                client,
                Some(&authorization),
                revision.map(|(original, _)| original),
            )?;
            let approved_evidence = &reviewed["evidence"];
            let current_evidence = &fresh["evidence"];
            let equivalent_review = match (target["kind"].as_str(), &context.companion) {
                (Some("companion"), Some(advance))
                    if approved_evidence["expectedHostToken"] == advance.approved_token
                        && current_evidence["expectedHostToken"] == advance.successor =>
                {
                    project_approved_cleanup_review(
                        target,
                        &fresh,
                        approved_evidence,
                        &["expectedHostToken", "revision"],
                    )?
                }
                (Some("gateway-module"), _) => {
                    let gateway = target["gatewayId"]
                        .as_str()
                        .ok_or("Cleanup gateway is unavailable.")?;
                    if let Some(removed) = context.forgotten_gateway_modules.get(gateway) {
                        if !Self::gateway_module_forget_batch_matches(
                            approved_evidence,
                            current_evidence,
                            removed,
                        ) {
                            return Err("The CAN roster changed outside this approved batch. Review cleanup again.".into());
                        }
                        project_approved_cleanup_review(
                            target,
                            &fresh,
                            approved_evidence,
                            &[
                                "expectedRosterHash",
                                "batchContextHash",
                                "batchRoster",
                                "batchTargetHash",
                            ],
                        )?
                    } else {
                        fresh.clone()
                    }
                }
                _ => fresh.clone(),
            };
            // Compare every reviewed field, including the full graph's native
            // fingerprint, not just the bounded aggregate counts.
            for field in ["eligible", "effect", "profileReferences", "evidence", "reason"] {
                if equivalent_review[field] != reviewed[field] {
                    return Err("Device cleanup evidence changed. Review this target again.".into());
                }
            }
            if fresh["eligible"] != true {
                return Err("The cleanup target is no longer eligible.".into());
            }
            let mut args = target.clone();
            for (key, value) in current_evidence
                .as_object()
                .ok_or("Cleanup evidence is unavailable.")?
            {
                args[key] = value.clone();
            }
            let response = match target["kind"].as_str() {
                Some("controller") => {
                    let (plan, evidence) = self.mcp_controller_identity_preview(
                        ControllerIdentityEdit::Forget,
                        &args,
                        &authorization,
                    )?;
                    if evidence["profileReferences"]["retired"]
                        .as_array()
                        .is_none_or(|references| !references.is_empty())
                    {
                        return Err(
                            "Saved controller profile references changed. Review cleanup again.".into(),
                        );
                    }
                    self.mcp_approved_controller_identity_edit(&plan, authorization)
                }
                Some("gateway-module") => {
                    let plan = self.prepare_gateway_module_forget(&args, &authorization)?;
                    let response = self.mcp_approved_gateway_module_forget(&plan, authorization);
                    let receipt = &response["state"]["gatewayModuleForget"];
                    if response["ok"] == true
                        && receipt["forgotten"] == true
                        && receipt["gatewayId"] == target["gatewayId"]
                        && receipt["moduleId"] == target["moduleId"]
                    {
                        let gateway = target["gatewayId"].as_str().expect("reviewed gateway ID");
                        let module = target["moduleId"].as_str().expect("reviewed module ID");
                        context
                            .forgotten_gateway_modules
                            .entry(gateway.into())
                            .or_default()
                            .push(module.into());
                    }
                    response
                }
                Some("companion") => {
                    let approved_token = approved_evidence["expectedHostToken"]
                        .as_str()
                        .ok_or("The approved companion snapshot is unavailable.")?;
                    let (response, successor) = self.cleanup_execute_companion(
                        target,
                        &args,
                        expected_owner,
                        client,
                        authorization,
                    )?;
                    context.companion = Some(CompanionAdvance {
                        approved_token: approved_token.into(),
                        successor,
                    });
                    response
                }
                Some("remembered") => {
                    let (original, current) = revision.ok_or("Remembered revision is unavailable.")?;
                    let response = self.cleanup_execute_history(
                        target,
                        current,
                        expected_owner,
                        client,
                        authorization,
                    )?;
                    if response["ok"] == true {
                        let receipt = response["state"]["deviceHistory"]["revision"].as_u64()
                            .ok_or("Cleanup completed without a verifiable native revision. Refresh before continuing.")?;
                        if receipt != current.checked_add(1).ok_or("Remembered revision overflow.")? {
                            return Err("Cleanup completed without the expected native revision. Refresh before continuing.".into());
                        }
                        context.remembered = Some((original, receipt));
                        // Preserve the verified successful receipt while fencing
                        // subsequent removals if another writer followed it.
                        context.remembered_changed = self
                            .ui_preferences
                            .read("remembered")
                            .map_or(true, |entry| entry.revision != receipt);
                    }
                    response
                }
                _ => return Err("Unsupported cleanup target.".into()),
            };
            Ok(response)
        })();
        match result {
            Ok(response) => response,
            Err(error) => {
                let mut response = self.error(&error, None);
                response["reviewRequired"] = json!(true);
                response
            }
        }
    }

    pub(super) fn cleanup_execution_owner(&self, expected: &Value) -> Result<(), String> {
        let expected = serde_json::from_value(expected.clone())
            .map_err(|_| "Provide the exact approved active owner or null.")?;
        let session = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
        session.check_expected_owner(&expected)?;
        session.guard_request("claim")
    }

    fn cleanup_execute_history(
        &self,
        target: &Value,
        revision: u64,
        expected_owner: &Value,
        client: &str,
        authorization: McpAuthorization,
    ) -> Result<Value, String> {
        let id = target["id"]
            .as_str()
            .ok_or("Remembered identity is unavailable.")?;
        if id.starts_with("gateway:") {
            return Ok(self.mcp_approved_gateway_history_remove_with_owner(
                id,
                revision,
                client,
                authorization,
                Some(expected_owner),
            ));
        }
        // Unlike generic local-history removal, batch cleanup promises no
        // referenced targets. Hold profile edits out through the native CAS.
        let _profile = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
        self.cleanup_execution_owner(expected_owner)?;
        self.games.guard_request(&json!({"command":"claim"}))?;
        let memory = self.ui_preferences.read("remembered")?;
        if memory.revision != revision {
            return Err("Remembered history changed. Review cleanup again.".into());
        }
        let row = memory.value["components"]
            .as_array()
            .and_then(|rows| rows.iter().find(|row| row["id"] == id))
            .ok_or("Remembered target is unavailable.")?;
        if row["hidden"] == true {
            return Err("Restore visibility before cleanup.".into());
        }
        let mut sources = BTreeSet::from([
            id.to_owned(),
            id.strip_prefix("resource:").unwrap_or(id).to_owned(),
        ]);
        for target in row["targets"].as_array().into_iter().flatten() {
            if let Some(id) = target["id"].as_str() {
                sources.insert(id.into());
            }
        }
        for evidence in row["evidence"].as_array().into_iter().flatten() {
            if let Some(id) = evidence
                .as_str()
                .and_then(|value| value.strip_prefix("binding-source:"))
            {
                sources.insert(id.into());
            }
        }
        if !self.cleanup_profile_references(sources)?.is_empty() {
            return Err("Saved profile references changed. Review cleanup again.".into());
        }
        let _authority = self.mcp_authorization_guard(Some(&authorization))?;
        Ok(self.device_history_response(self.ui_preferences.remove_device_history(id, revision)))
    }

    fn cleanup_execute_companion(
        &self,
        target: &Value,
        args: &Value,
        expected_owner: &Value,
        client: &str,
        authorization: McpAuthorization,
    ) -> Result<(Value, String), String> {
        let id = target["companionId"]
            .as_str()
            .ok_or("Companion identity is unavailable.")?;
        let token = args["expectedHostToken"]
            .as_str()
            .ok_or("Companion snapshot is unavailable.")?;
        let plan = self.mcp_companion_revocation_preview(id, token, &authorization)?;
        if !plan.is_offline() {
            return Err("The companion connection changed after cleanup review.".into());
        }
        let _profile = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
        let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
        let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
        self.cleanup_execution_owner(expected_owner)?;
        self.check_companion_control_authority(&authorization, "companion_revoke")?;
        let inventory = self
            .companion_host
            .request_external(&json!({"command":"companion_inventory","clientId":client}))?;
        let instances = inventory["host"]["instances"]
            .as_array()
            .ok_or("Companion assignments are unavailable.")?;
        let ids = instances
            .iter()
            .filter(|row| row["companionId"] == id)
            .map(|row| {
                row["instanceId"]
                    .as_str()
                    .ok_or("Companion assignment identity is unavailable.")
            })
            .collect::<Result<Vec<_>, _>>()?;
        let sources = self.profile_resources.companion_cleanup_source_ids(id, &ids)?;
        if !self.cleanup_profile_references(sources)?.is_empty() {
            return Err("Saved companion profile references changed. Review cleanup again.".into());
        }
        let (state, successor) = self.companion_host.revoke_admitted_with_snapshot(&plan, || {
            self.check_mcp_authorization(Some(&authorization))
        })?;
        Ok((json!({"ok":true,"state":{"companions":state}}), successor))
    }
}
