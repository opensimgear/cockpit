use super::{operation_ledger::Proposal, *};
use super::approval_journal::{Phase, Record};
use super::durable_approval::store_unavailable;
use crate::gateways::McpAuthorization;

#[derive(Clone, Copy)]
pub(crate) enum BackupAction {
    Remove,
    Restore,
}

#[derive(Clone, Copy)]
pub(crate) enum ApprovalAction {
    ProfileDelete,
    RetiredOutputAcknowledge,
    CompanionPairing,
    CompanionRevocation,
    CompanionListener,
    GameRemove,
    GameIntegrationRemove,
    DiscoveryApply,
    TagDefinitions,
    ActivityClear,
    ActivityRetention,
    Integration(IntegrationAction),
    Backup(BackupAction),
}

impl ApprovalAction {
    pub(crate) fn from_tool(name: &str) -> Option<Self> {
        match name {
            "profile_delete" => Some(Self::ProfileDelete),
            "profile_retired_recovery_acknowledge" => Some(Self::RetiredOutputAcknowledge),
            "companion_approve" => Some(Self::CompanionPairing),
            "companion_revoke" => Some(Self::CompanionRevocation),
            "companion_listener_save" => Some(Self::CompanionListener),
            "game_remove" => Some(Self::GameRemove),
            "game_integration_remove" => Some(Self::GameIntegrationRemove),
            "game_discovery_apply" => Some(Self::DiscoveryApply),
            "game_tag_definitions_save" => Some(Self::TagDefinitions),
            "activity_clear" => Some(Self::ActivityClear),
            "activity_settings_save" => Some(Self::ActivityRetention),
            "mcp_settings_update" => Some(Self::Integration(IntegrationAction::Listener)),
            "mcp_credential_revoke" => Some(Self::Integration(IntegrationAction::Revoke)),
            "mcp_credential_create" => Some(Self::Integration(IntegrationAction::Create)),
            "mcp_credential_rotate" => Some(Self::Integration(IntegrationAction::Rotate)),
            "storage_remove" => Some(Self::Backup(BackupAction::Remove)),
            "storage_restore" => Some(Self::Backup(BackupAction::Restore)),
            _ => None,
        }
    }

    pub(crate) fn is_conditional(self) -> bool {
        matches!(self, Self::DiscoveryApply | Self::TagDefinitions | Self::ActivityRetention)
    }

    pub(crate) fn tool(self) -> &'static str {
        match self {
            Self::ProfileDelete => "profile_delete",
            Self::RetiredOutputAcknowledge => "profile_retired_recovery_acknowledge",
            Self::CompanionPairing => "companion_approve",
            Self::CompanionRevocation => "companion_revoke",
            Self::CompanionListener => "companion_listener_save",
            Self::GameRemove => "game_remove",
            Self::GameIntegrationRemove => "game_integration_remove",
            Self::DiscoveryApply => "game_discovery_apply",
            Self::TagDefinitions => "game_tag_definitions_save",
            Self::ActivityClear => "activity_clear",
            Self::ActivityRetention => "activity_settings_save",
            Self::Integration(action) => action.tool(),
            Self::Backup(BackupAction::Remove) => "storage_remove",
            Self::Backup(BackupAction::Restore) => "storage_restore",
        }
    }
}

#[derive(Clone)]
pub(super) enum TargetEvidence {
    Profile { owner: Value },
    RetiredOutput { reference: crate::profile_retired_recovery::JournalRef },
    CompanionPairing(osg_companion_service::PairingApproval),
    CompanionRevocation(osg_companion_service::CompanionRevocation),
    CompanionListener(crate::companion_host::ListenerApproval),
    Game,
    GameIntegrationRemoval { plan: crate::games::IntegrationRemovalPlan, folder: Option<String> },
    Discovery { actions: Arc<Value>, plan: String },
    TagDefinitions { arguments: Arc<Value> },
    ActivityClear,
    ActivityRetention { days: u32 },
    Integration(IntegrationChange),
    Backup { action: BackupAction, epoch: String },
}

pub(crate) struct ApprovalPrompt {
    pub(crate) action: ApprovalAction,
    pub(crate) operation: String,
    pub(crate) proposal: String,
    pub(crate) target: String,
    pub(crate) name: String,
    pub(crate) revision: u64,
}

impl Tools {
    pub(crate) fn prepare_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        action: ApprovalAction,
        args: &Value,
        client: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let tool = action.tool();
        Self::validate_call(tool, args, client)?;
        let operation = text(args, "operationId")?;
        if !canonical_uuid(operation) {
            return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for operationId.", false));
        }
        if let ApprovalAction::Integration(action) = action {
            return self.prepare_integration_approval(action, args, client, operation);
        }
        if matches!(action, ApprovalAction::GameIntegrationRemove) {
            return self.prepare_integration_removal(manager, authorization, args, client, operation);
        }
        if matches!(action, ApprovalAction::RetiredOutputAcknowledge) {
            return self.prepare_retired_output_acknowledgement(manager, authorization, args, client, operation);
        }
        if matches!(action, ApprovalAction::CompanionPairing) {
            return self.prepare_companion_pairing(manager, authorization, args, client, operation);
        }
        if matches!(action, ApprovalAction::CompanionRevocation) {
            return self.prepare_companion_revocation(manager, authorization, args, client, operation);
        }
        if matches!(action, ApprovalAction::CompanionListener) {
            return self.prepare_companion_listener(manager, authorization, args, client, operation);
        }
        if matches!(action, ApprovalAction::ActivityClear) {
            let signature = digest(&json!([tool, args]));
            if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
                return Ok((reply, None));
            }
            let (through, count) = manager.mcp_activity_clear_preview(authorization)
                .map_err(|error| super::native_error(&error))?;
            let proposal = Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: "activity-history".into(),
                revision: through,
                evidence: TargetEvidence::ActivityClear,
                expires: Instant::now() + Duration::from_secs(120),
            };
            return self.submit_approval(client, operation, signature, action, format!("Events included {count}"), proposal);
        }
        let game = matches!(action, ApprovalAction::GameRemove);
        let target = text(args, if game { "gameId" } else { "id" })?;
        if !game && !canonical_uuid(target) {
            return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for id.", false));
        }
        let revision = args["expectedRevision"].as_u64()
            .ok_or_else(|| failure("invalid_arguments", "An exact revision is required.", false))?;
        let signature = digest(&json!([tool, target, revision]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let (name, evidence) = match action {
            ApprovalAction::ProfileDelete => self.inspect_profile_delete(target, revision, client)?,
            ApprovalAction::GameRemove => self.inspect_game_remove(target, revision, client)?,
            ApprovalAction::Backup(action) => self.inspect_backup(action, target, revision, client)?,
            ApprovalAction::DiscoveryApply | ApprovalAction::TagDefinitions | ApprovalAction::ActivityClear
            | ApprovalAction::ActivityRetention | ApprovalAction::Integration(_) | ApprovalAction::GameIntegrationRemove
            | ApprovalAction::RetiredOutputAcknowledge | ApprovalAction::CompanionPairing
            | ApprovalAction::CompanionRevocation | ApprovalAction::CompanionListener =>
                return Err(failure("policy_unavailable", "This approval requires the native plan preview.", false)),
        };
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: target.into(),
            revision,
            evidence,
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal)
    }

    pub(crate) fn prepare_conditional_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        action: ApprovalAction,
        args: &Value,
        client: &str,
    ) -> Result<Option<(Value, Option<ApprovalPrompt>)>, Value> {
        let tool = action.tool();
        Self::validate_call(tool, args, client)?;
        let operation = text(args, "operationId")?;
        if !canonical_uuid(operation) {
            return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for operationId.", false));
        }
        // Routine calls use the same signature and replay after the snapshot changes.
        let signature = digest(&json!([tool, args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok(Some((reply, None)));
        }
        if matches!(action, ApprovalAction::ActivityRetention) {
            let days = args["retentionDays"].as_u64().and_then(|days| u32::try_from(days).ok())
                .ok_or_else(|| failure("invalid_arguments", "Provide the exact retention period in days.", false))?;
            let Some((revision, current)) = manager.mcp_activity_retention_preview(days, authorization)
                .map_err(|error| super::native_error(&error))? else { return Ok(None); };
            let proposal = Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: "activity-retention".into(),
                revision,
                evidence: TargetEvidence::ActivityRetention { days },
                expires: Instant::now() + Duration::from_secs(120),
            };
            let name = format!("Current retention {current} days\nProposed retention {days} days");
            return self.submit_approval(client, operation, signature, action, name, proposal).map(Some);
        }
        if matches!(action, ApprovalAction::TagDefinitions) {
            let mut request = select(args, &["tags", "expectedTags"]);
            request["command"] = json!(tool);
            request["clientId"] = json!(native_client(client));
            let Some((revision, removed, assignments, summaries)) = manager.mcp_tag_approval_preview(&request, authorization)
                .map_err(|error| super::native_error(&error))? else { return Ok(None); };
            let name = approval_summary(
                format!("Tags to delete {removed}\nSaved assignments to remove {assignments}"),
                &summaries, removed, "tags",
            );
            let proposal = Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: "game-tags".into(),
                revision,
                evidence: TargetEvidence::TagDefinitions { arguments: Arc::new(select(args, &["tags", "expectedTags"])) },
                expires: Instant::now() + Duration::from_secs(120),
            };
            return self.submit_approval(client, operation, signature, action, name, proposal).map(Some);
        }
        let scan = text(args, "scanId")?;
        if !canonical_uuid(scan) {
            return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for scanId.", false));
        }
        let request = json!({"command":tool,"clientId":native_client(client),"scanId":scan,"actions":args["actions"]});
        let Some((revision, affected, plan, summaries)) = manager.mcp_discovery_approval_preview(&request, authorization)
            .map_err(|error| super::native_error(&error))? else { return Ok(None); };
        let installation = if affected == 1 { "installation" } else { "installations" };
        let name = approval_summary(format!("{affected} saved {installation} affected."), &summaries, affected, "installations");
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: scan.into(),
            revision,
            evidence: TargetEvidence::Discovery { actions: Arc::new(args["actions"].clone()), plan },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal).map(Some)
    }

    pub(super) fn submit_approval(&self, client: &str, operation: &str, signature: String, action: ApprovalAction, name: String, proposal: Proposal) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let prompt = ApprovalPrompt {
            action, operation: operation.into(), proposal: proposal.id.clone(), target: proposal.target.clone(), name, revision: proposal.revision,
        };
        self.with_approval_journal(|journal| {
            let Some(journal) = journal else {
                let (reply, fresh) = self.with_ledger(|ledger| ledger.submit(client, operation, signature, proposal))?;
                return Ok((reply, fresh.then_some(prompt)));
            };
            let admission = self.with_ledger(|ledger| ledger.begin(client, operation, signature.clone()))?;
            if let Admission::Reply(reply) = admission {
                return Ok((reply, None));
            }
            let record = Record {
                client: client.into(),
                operation: operation.into(),
                signature,
                proposal: prompt.proposal.clone(),
                phase: Phase::Awaiting,
            };
            if journal.insert(record).is_err() {
                let mut error = store_unavailable();
                error["operationId"] = json!(operation);
                self.with_ledger(|ledger| ledger.finish(client, operation, &error));
                return Err(error);
            }
            Ok((self.with_ledger(|ledger| ledger.publish_approval(client, operation, proposal)), Some(prompt)))
        })
    }

    fn inspect_profile_delete(&self, profile: &str, revision: u64, client: &str) -> Result<(String, TargetEvidence), Value> {
        if profile == osg_profiles::DEFAULT_PROFILE_ID {
            return Err(failure("invalid_arguments", "The Default profile cannot be deleted.", false));
        }
        let data = self.native("profile_assignments_get", json!({"id":profile}), client, Some("profiles"))?;
        let document = &data["document"];
        if document["id"] != profile || document["revision"] != revision {
            return Err(failure("revision_conflict", "The saved profile changed. Read its current revision before requesting approval.", false));
        }
        let name = text(document, "name")?.to_owned();
        let state = self.native("profile_status", json!({}), client, Some("profiles"))?;
        let owner = state["profileSession"].get("owner").cloned()
            .ok_or_else(|| failure("native_rejected", "The active profile owner could not be verified.", false))?;
        Ok((name, TargetEvidence::Profile { owner }))
    }

    fn inspect_backup(&self, action: BackupAction, backup: &str, revision: u64, client: &str) -> Result<(String, TargetEvidence), Value> {
        let status = self.native("storage_status", json!({}), client, Some("storage"))?;
        if status["revision"] != revision {
            return Err(failure("revision_conflict", "The backup inventory changed. Read its current revision before requesting approval.", false));
        }
        if status["restartRequired"] == true {
            return Err(failure("native_rejected", "A restore is already queued. Restart Cockpit to continue.", false));
        }
        if !status["backups"].as_array().is_some_and(|entries| entries.iter().any(|entry| entry["id"] == backup)) {
            return Err(failure("not_found", "The saved backup no longer exists.", false));
        }
        let epoch = status["epoch"].as_str().filter(|epoch| {
            epoch.len() == 32 && epoch.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        })
            .ok_or_else(|| failure("native_rejected", "The backup database incarnation could not be verified.", false))?;
        Ok(("Saved backup".into(), TargetEvidence::Backup { action, epoch: epoch.into() }))
    }

    fn inspect_game_remove(&self, game: &str, revision: u64, client: &str) -> Result<(String, TargetEvidence), Value> {
        let state = self.native("game_get_state", json!({}), client, Some("games"))?;
        if state["libraryRevision"].as_u64() != Some(revision) {
            return Err(failure("revision_conflict", "The game library changed. Read its current revision before requesting approval.", false));
        }
        let game = state["catalogue"].as_array().into_iter().flatten()
            .find(|record| record["id"] == game)
            .ok_or_else(|| failure("not_found", "The saved game registration no longer exists.", false))?;
        Ok((text(game, "name")?.to_owned(), TargetEvidence::Game))
    }

    pub(crate) fn retire_approvals(&self, client: &str) {
        self.with_ledger(|ledger| ledger.retire_approvals(client));
    }

    pub(crate) fn retire_proposal(&self, client: &str, operation: &str, proposal: &str, busy: bool) -> Value {
        self.with_ledger(|ledger| ledger.retire_proposal(client, operation, proposal, busy))
    }

    pub(crate) fn decide_approval(
        &self,
        manager: &Arc<GatewayManager>,
        authorization: McpAuthorization,
        client: &str,
        operation: &str,
        proposal_id: &str,
        approved: bool,
        execute_integration: impl FnOnce(IntegrationChange, &str, u64, Instant) -> Result<Value, String>,
    ) {
        self.decide_and_execute_approval(client, operation, proposal_id, approved, |proposal| {
            Self::execute_native_approval(manager, authorization, client, proposal, execute_integration)
        });
    }

    pub(super) fn decide_and_execute_approval(
        &self,
        client: &str,
        operation: &str,
        proposal_id: &str,
        approved: bool,
        execute: impl FnOnce(Proposal) -> Value,
    ) {
        let proposal = self.with_ledger(|ledger| ledger.decide(client, operation, proposal_id, approved));
        let Some(proposal) = proposal else {
            if !approved {
                let status = self.with_ledger(|ledger| ledger.status(client, operation));
                if status["data"]["state"] == "rejected" && status["data"]["proposalId"] == proposal_id {
                    let _ = self.record_approval_phase(client, operation, proposal_id, Phase::Rejected);
                }
            }
            return;
        };
        if let Err(mut error) = self.record_approval_phase(client, operation, proposal_id, Phase::Executing) {
            error["operationId"] = json!(operation);
            self.with_ledger(|ledger| ledger.finish_approval(client, operation, &error));
            return;
        }
        let restore = matches!(&proposal.evidence, TargetEvidence::Backup { action: BackupAction::Restore, .. });
        let mut result = match self.execute_admitted(client, operation, || execute(proposal)) {
            Ok(result) => result,
            Err(_) => {
                let _ = self.record_approval_phase(client, operation, proposal_id, Phase::Uncertain);
                return;
            }
        };
        result["operationId"] = json!(operation);
        let _ = self.record_approval_phase(client, operation, proposal_id, operation_ledger::approval_outcome(&result));
        self.with_ledger(|ledger| {
            ledger.finish_approval(client, operation, &result);
            if restore && result["ok"] == true {
                ledger.retire_for_restore();
            }
        });
    }

    fn execute_native_approval(
        manager: &Arc<GatewayManager>,
        authorization: McpAuthorization,
        client: &str,
        proposal: Proposal,
        execute_integration: impl FnOnce(IntegrationChange, &str, u64, Instant) -> Result<Value, String>,
    ) -> Value {
        let authorization = authorization.valid_until(proposal.expires);
        let mut request = json!({"clientId":native_client(client),"expectedRevision":proposal.revision});
        let discovery = matches!(&proposal.evidence, TargetEvidence::Discovery { .. });
        let saved_tags = match &proposal.evidence {
            TargetEvidence::TagDefinitions { arguments } => Some(arguments["tags"].clone()),
            _ => None,
        };
        let (response, section) = match proposal.evidence {
            TargetEvidence::Profile { owner } => {
                request["command"] = json!("profile_delete");
                request["id"] = json!(proposal.target);
                (manager.mcp_approved_profile_delete(request, owner, authorization), "profiles")
            }
            TargetEvidence::Game => {
                request["command"] = json!("game_remove");
                request["gameId"] = json!(proposal.target);
                (manager.mcp_approved_game_remove(request, authorization), "games")
            }
            TargetEvidence::GameIntegrationRemoval { plan, folder } => {
                let request = integration_removal::integration_removal_request(client, &proposal.target, folder.as_deref());
                (manager.mcp_approved_integration_removal(request, plan, authorization), "integrationRemoval")
            }
            TargetEvidence::RetiredOutput { reference } => {
                let mut request = retired_recovery_approval::native_request(client, &reference);
                request["target"] = json!(proposal.target);
                (manager.mcp_approved_retired_recovery_acknowledgement(request, authorization), "retiredRecovery")
            }
            TargetEvidence::CompanionPairing(plan) => {
                (manager.mcp_approved_companion_pairing(plan, authorization), "companions")
            }
            TargetEvidence::CompanionRevocation(plan) => {
                (manager.mcp_approved_companion_revocation(plan, authorization), "companions")
            }
            TargetEvidence::CompanionListener(plan) => {
                (manager.mcp_approved_companion_listener(plan, authorization), "companionListener")
            }
            TargetEvidence::Discovery { actions, plan } => {
                request["command"] = json!("game_discovery_apply");
                request["scanId"] = json!(proposal.target);
                request["actions"] = (*actions).clone();
                request["expectedPlan"] = json!(plan);
                (manager.mcp_approved_discovery_apply(request, authorization), "games")
            }
            TargetEvidence::TagDefinitions { arguments } => {
                request["command"] = json!("game_tag_definitions_save");
                request["tags"] = arguments["tags"].clone();
                request["expectedTags"] = arguments["expectedTags"].clone();
                (manager.mcp_approved_tag_definitions(request, authorization), "games")
            }
            TargetEvidence::ActivityClear => (
                manager.mcp_approved_activity_clear(proposal.revision, authorization), "activityDeleted",
            ),
            TargetEvidence::ActivityRetention { days } => (
                manager.mcp_approved_activity_retention(days, proposal.revision, authorization), "activitySettings",
            ),
            TargetEvidence::Integration(change) => {
                return match execute_integration(change, &proposal.target, proposal.revision, proposal.expires) {
                    Ok(data) => json!({"ok":true,"data":data}),
                    Err(error) => super::native_error(&error),
                };
            }
            TargetEvidence::Backup { action, epoch } => {
                request["command"] = json!(ApprovalAction::Backup(action).tool());
                request["id"] = json!(proposal.target);
                if matches!(action, BackupAction::Restore) {
                    request["confirmed"] = json!(true);
                }
                (manager.mcp_approved_storage(request, json!(epoch), authorization), "storage")
            }
        };
        match native_result(response, Some(section)) {
            Ok(_) if saved_tags.is_some() => json!({"ok":true,"data":{"tags":saved_tags}}),
            Ok(data) if discovery => json!({"ok":true,"data":{
                "scanId":proposal.target,"status":"applied","gameCount":data["catalogue"].as_array().map(Vec::len)
            }}),
            Ok(_) if section == "games" => json!({"ok":true,"data":{
                "gameId":proposal.target,"name":null,"tagIds":[],"selectedInstallationId":null,"removed":true
            }}),
            Ok(data) => json!({"ok":true,"data":data}),
            Err(error) => error,
        }
    }
}

fn approval_summary(mut summary: String, entries: &[String], total: usize, noun: &str) -> String {
    for entry in entries {
        summary.push('\n');
        summary.extend(entry.chars().map(|ch| if ch.is_control() { ' ' } else { ch }));
    }
    if total > entries.len() {
        summary.push_str(&format!("\n{} more affected {noun}.", total - entries.len()));
    }
    summary
}
