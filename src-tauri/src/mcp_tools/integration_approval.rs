use super::{approval::TargetEvidence, operation_ledger::Proposal, *};

#[derive(Clone, Copy)]
pub(crate) enum IntegrationAction {
    Listener,
    Revoke,
}

impl IntegrationAction {
    pub(super) fn tool(self) -> &'static str {
        match self {
            Self::Listener => "mcp_settings_update",
            Self::Revoke => "mcp_credential_revoke",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum IntegrationChange {
    Listener { enabled: bool, port: u16 },
    Revoke,
}

impl IntegrationChange {
    pub(super) fn action(self) -> IntegrationAction {
        match self {
            Self::Listener { .. } => IntegrationAction::Listener,
            Self::Revoke => IntegrationAction::Revoke,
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
        let revision = args["expectedSettingsRevision"].as_u64()
            .ok_or_else(|| failure("invalid_arguments", "Provide the exact MCP settings revision.", false))?;
        let status = self.integration_tool("mcp_settings_get", &Value::Null)?;
        if status["settingsRevision"] != revision {
            return Err(failure("revision_conflict", "The MCP settings changed. Read the current revision.", false));
        }
        let (target, name, change) = match action {
            IntegrationAction::Listener => {
                let enabled = args["enabled"] == true;
                let port = args["port"].as_u64().and_then(|number| u16::try_from(number).ok())
                    .ok_or_else(|| failure("invalid_arguments", "Provide the exact listener port.", false))?;
                let name = if enabled { format!("Enable on loopback port {port}") }
                    else { format!("Disable listener and save port {port}") };
                ("mcp-listener".into(), name, IntegrationChange::Listener { enabled, port })
            }
            IntegrationAction::Revoke => {
                let target = text(args, "id")?;
                if !canonical_uuid(target) {
                    return Err(failure("invalid_arguments", "Use a canonical lowercase UUID for id.", false));
                }
                let credential = status["credentials"].as_array().into_iter().flatten()
                    .find(|credential| credential["id"] == target)
                    .ok_or_else(|| failure("not_found", "That MCP credential no longer exists.", false))?;
                let name = format!("{} ({} access)", text(credential, "name")?, text(credential, "scope")?);
                (target.into(), name, IntegrationChange::Revoke)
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
