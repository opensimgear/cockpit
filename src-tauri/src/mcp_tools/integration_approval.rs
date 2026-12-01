use super::{approval::TargetEvidence, operation_ledger::Proposal, *};

#[derive(Clone, Copy)]
pub(crate) enum IntegrationAction {
    Listener,
    Revoke,
    Create,
    Rotate,
    ApiProviderRemove,
    ApiProviderEnroll,
    ApiProviderProbeDraft,
}

impl IntegrationAction {
    pub(super) fn tool(self) -> &'static str {
        match self {
            Self::Listener => "mcp_settings_update",
            Self::Revoke => "mcp_credential_revoke",
            Self::Create => "mcp_credential_create",
            Self::Rotate => "mcp_credential_rotate",
            Self::ApiProviderRemove => "assistant_api_connection_remove",
            Self::ApiProviderEnroll => "assistant_api_connection_enroll",
            Self::ApiProviderProbeDraft => "assistant_api_connection_probe_draft",
        }
    }
}

#[derive(Clone)]
pub(crate) enum IntegrationChange {
    Listener { enabled: bool, port: u16 },
    Revoke,
    Create { name: String, scope: String },
    Rotate,
    ApiProviderRemove,
    ApiProviderEnroll { endpoint: String, model: String },
    ApiProviderProbeDraft { endpoint: String, model: String },
}

impl IntegrationChange {
    pub(super) fn action(&self) -> IntegrationAction {
        match self {
            Self::Listener { .. } => IntegrationAction::Listener,
            Self::Revoke => IntegrationAction::Revoke,
            Self::Create { .. } => IntegrationAction::Create,
            Self::Rotate => IntegrationAction::Rotate,
            Self::ApiProviderRemove => IntegrationAction::ApiProviderRemove,
            Self::ApiProviderEnroll { .. } => IntegrationAction::ApiProviderEnroll,
            Self::ApiProviderProbeDraft { .. } => IntegrationAction::ApiProviderProbeDraft,
        }
    }
}

impl Tools {
    pub(super) fn prepare_integration_approval(
        &self,
        action: IntegrationAction,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let (revision, status) = if matches!(action, IntegrationAction::ApiProviderRemove | IntegrationAction::ApiProviderEnroll | IntegrationAction::ApiProviderProbeDraft) {
            let revision = args["expectedRevision"].as_u64()
                .ok_or_else(|| failure("invalid_arguments", "Provide the exact saved API connection revision.", false))?;
            let status = self.api_connection("assistant_api_connection_get", &json!({}), || Ok(()))?;
            if status["revision"] != revision {
                return Err(failure("revision_conflict", "The API connection changed. Read the current revision.", false));
            }
            if matches!(action, IntegrationAction::ApiProviderRemove)
                && status["provider"].is_null() && status["unavailable"] != true {
                return Err(failure("not_found", "There is no saved API connection to remove.", false));
            }
            if matches!(action, IntegrationAction::ApiProviderEnroll) && status["unavailable"] == true {
                return Err(failure("provider_settings_failed", "Remove the unreadable saved API connection before enrolling another.", false));
            }
            (revision, status)
        } else {
            let revision = args["expectedSettingsRevision"].as_u64()
                .ok_or_else(|| failure("invalid_arguments", "Provide the exact MCP settings revision.", false))?;
            let status = self.integration_status()?;
            if status["settingsRevision"] != revision {
                return Err(failure("revision_conflict", "The MCP settings changed. Read the current revision.", false));
            }
            (revision, status)
        };
        let (target, name, change) = match action {
            IntegrationAction::ApiProviderEnroll | IntegrationAction::ApiProviderProbeDraft => {
                let endpoint = text(args, "endpoint")?;
                let model = text(args, "model")?;
                let destination = crate::mcp::chat_completions::validate_provider_binding(endpoint, model)
                    .map_err(|error| failure("invalid_arguments", &error, false))?;
                let change = if matches!(action, IntegrationAction::ApiProviderEnroll) {
                    IntegrationChange::ApiProviderEnroll { endpoint: endpoint.into(), model: model.into() }
                } else {
                    IntegrationChange::ApiProviderProbeDraft { endpoint: endpoint.into(), model: model.into() }
                };
                (
                    "assistant-api-provider".into(),
                    format!("Endpoint: {destination}\nModel: {model}"),
                    change,
                )
            }
            IntegrationAction::ApiProviderRemove => {
                let name = status["provider"]["model"].as_str()
                    .unwrap_or("Unreadable saved API connection").to_owned();
                ("assistant-api-provider".into(), name, IntegrationChange::ApiProviderRemove)
            }
            IntegrationAction::Listener => {
                let enabled = args["enabled"] == true;
                let port = args["port"].as_u64().and_then(|number| u16::try_from(number).ok())
                    .ok_or_else(|| failure("invalid_arguments", "Provide the exact listener port.", false))?;
                let name = if enabled { format!("Enable on loopback port {port}") }
                    else { format!("Disable listener and save port {port}") };
                ("mcp-listener".into(), name, IntegrationChange::Listener { enabled, port })
            }
            IntegrationAction::Create => {
                let name = text(args, "name")?.trim();
                let scope = text(args, "scope")?;
                if name.is_empty() || name.len() > 80 || name.chars().any(char::is_control) {
                    return Err(failure("invalid_arguments", "Use a credential name of 1–80 bytes without control characters.", false));
                }
                let display = if scope == "write" { "Configure" } else { "Read only" };
                ("mcp-credentials".into(), format!("{name} ({display})"),
                    IntegrationChange::Create { name: name.into(), scope: scope.into() })
            }
            IntegrationAction::Revoke | IntegrationAction::Rotate => {
                let target = text(args, "id")?;
                if !canonical_uuid(target) {
                    return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for id.", false));
                }
                let credential = status["credentials"].as_array().into_iter().flatten()
                    .find(|credential| credential["id"] == target)
                    .ok_or_else(|| failure("not_found", "That MCP credential no longer exists.", false))?;
                let display = if credential["scope"] == "write" { "Configure" } else { "Read only" };
                let name = format!("{} ({display})", text(credential, "name")?);
                let change = match action {
                    IntegrationAction::Rotate => IntegrationChange::Rotate,
                    _ => IntegrationChange::Revoke,
                };
                (target.into(), name, change)
            }
        };
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target,
            revision,
            evidence: TargetEvidence::Integration(change),
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, ApprovalAction::Integration(action), name, proposal)
    }
}
