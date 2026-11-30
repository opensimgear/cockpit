use super::{operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

#[derive(Clone, Copy)]
pub(crate) enum BackupAction {
    Remove,
    Restore,
}

#[derive(Clone, Copy)]
pub(crate) enum ApprovalAction {
    ProfileDelete,
    GameRemove,
    DiscoveryApply,
    Backup(BackupAction),
}

impl ApprovalAction {
    pub(crate) fn from_tool(name: &str) -> Option<Self> {
        match name {
            "profile_delete" => Some(Self::ProfileDelete),
            "game_remove" => Some(Self::GameRemove),
            "game_discovery_apply" => Some(Self::DiscoveryApply),
            "storage_remove" => Some(Self::Backup(BackupAction::Remove)),
            "storage_restore" => Some(Self::Backup(BackupAction::Restore)),
            _ => None,
        }
    }

    pub(super) fn tool(self) -> &'static str {
        match self {
            Self::ProfileDelete => "profile_delete",
            Self::GameRemove => "game_remove",
            Self::DiscoveryApply => "game_discovery_apply",
            Self::Backup(BackupAction::Remove) => "storage_remove",
            Self::Backup(BackupAction::Restore) => "storage_restore",
        }
    }
}

#[derive(Clone)]
pub(super) enum TargetEvidence {
    Profile { owner: Value },
    Game,
    Discovery { actions: Arc<Value>, plan: String },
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
        action: ApprovalAction,
        args: &Value,
        client: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let tool = action.tool();
        Self::validate_call(tool, args, client)?;
        let operation = text(args, "operationId")?;
        let game = matches!(action, ApprovalAction::GameRemove);
        let target = text(args, if game { "gameId" } else { "id" })?;
        if !canonical_uuid(operation) {
            return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for operationId.", false));
        }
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
            ApprovalAction::DiscoveryApply => return Err(failure("policy_unavailable", "Discovery approval requires the native plan preview.", false)),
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

    pub(crate) fn prepare_discovery_approval(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
    ) -> Result<Option<(Value, Option<ApprovalPrompt>)>, Value> {
        let action = ApprovalAction::DiscoveryApply;
        let tool = action.tool();
        Self::validate_call(tool, args, client)?;
        let operation = text(args, "operationId")?;
        let scan = text(args, "scanId")?;
        if !canonical_uuid(operation) || !canonical_uuid(scan) {
            return Err(failure("invalid_arguments", "Use canonical lowercase UUIDs for scanId and operationId.", false));
        }
        // Routine discovery uses the same signature, so either result is
        // replayable even after the scan has applied or been replaced.
        let signature = digest(&json!([tool, args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok(Some((reply, None)));
        }
        let request = json!({"command":tool,"clientId":native_client(client),"scanId":scan,"actions":args["actions"]});
        let Some((revision, affected, plan, summaries)) = manager.mcp_discovery_approval_preview(&request, authorization)
            .map_err(|error| super::native_error(&error))? else { return Ok(None); };
        let installation = if affected == 1 { "installation" } else { "installations" };
        let mut name = format!("{affected} saved {installation} affected.");
        for summary in &summaries {
            name.push('\n');
            name.extend(summary.chars().map(|ch| if ch.is_control() { ' ' } else { ch }));
        }
        if affected > summaries.len() {
            name.push_str(&format!("\n{} more affected installations in this batch.", affected - summaries.len()));
        }
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: scan.into(),
            revision,
            evidence: TargetEvidence::Discovery { actions: Arc::new(args["actions"].clone()), plan },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal).map(Some)
    }

    fn submit_approval(&self, client: &str, operation: &str, signature: String, action: ApprovalAction, name: String, proposal: Proposal) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let prompt = ApprovalPrompt {
            action, operation: operation.into(), proposal: proposal.id.clone(), target: proposal.target.clone(), name, revision: proposal.revision,
        };
        let (reply, fresh) = self.with_ledger(|ledger| ledger.submit(client, operation, signature, proposal))?;
        Ok((reply, fresh.then_some(prompt)))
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
        manager: &GatewayManager,
        authorization: McpAuthorization,
        client: &str,
        operation: &str,
        proposal_id: &str,
        approved: bool,
    ) {
        let proposal = self.with_ledger(|ledger| ledger.decide(client, operation, proposal_id, approved));
        let Some(proposal) = proposal else { return; };
        let authorization = authorization.valid_until(proposal.expires);
        let mut request = json!({"clientId":native_client(client),"expectedRevision":proposal.revision});
        let discovery = matches!(&proposal.evidence, TargetEvidence::Discovery { .. });
        let (response, section, restore) = match proposal.evidence {
            TargetEvidence::Profile { owner } => {
                request["command"] = json!("profile_delete");
                request["id"] = json!(proposal.target);
                (manager.mcp_approved_profile_delete(request, owner, authorization), "profiles", false)
            }
            TargetEvidence::Game => {
                request["command"] = json!("game_remove");
                request["gameId"] = json!(proposal.target);
                (manager.mcp_approved_game_remove(request, authorization), "games", false)
            }
            TargetEvidence::Discovery { actions, plan } => {
                request["command"] = json!("game_discovery_apply");
                request["scanId"] = json!(proposal.target);
                request["actions"] = (*actions).clone();
                request["expectedPlan"] = json!(plan);
                (manager.mcp_approved_discovery_apply(request, authorization), "games", false)
            }
            TargetEvidence::Backup { action, epoch } => {
                request["command"] = json!(ApprovalAction::Backup(action).tool());
                request["id"] = json!(proposal.target);
                let restore = matches!(action, BackupAction::Restore);
                if restore {
                    request["confirmed"] = json!(true);
                }
                (manager.mcp_approved_storage(request, json!(epoch), authorization), "storage", restore)
            }
        };
        let mut result = match native_result(response, Some(section)) {
            Ok(data) if discovery => json!({"ok":true,"data":{
                "scanId":proposal.target,"status":"applied","gameCount":data["catalogue"].as_array().map(Vec::len)
            }}),
            Ok(_) if section == "games" => json!({"ok":true,"data":{
                "gameId":proposal.target,"name":null,"tagIds":[],"selectedInstallationId":null,"removed":true
            }}),
            Ok(data) => json!({"ok":true,"data":data}),
            Err(error) => error,
        };
        result["operationId"] = json!(operation);
        self.with_ledger(|ledger| {
            ledger.finish_approval(client, operation, &result);
            if restore && result["ok"] == true {
                ledger.retire_for_restore();
            }
        });
    }
}
