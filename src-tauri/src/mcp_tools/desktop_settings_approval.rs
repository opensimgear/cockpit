use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn prepare_desktop_output_settings(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::DesktopOutputSettings;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        if args.get("gameId").is_some() {
            return Err(failure(
                "invalid_arguments",
                "Desktop output settings do not take a game ID.",
                false,
            ));
        }
        let mut request = select(
            args,
            &[
                "scope",
                "expectedSettingsRevision",
                "expectedActiveOwner",
                "settings",
            ],
        );
        request["command"] = json!("profile_local_settings_save");
        request["clientId"] = json!(native_client(client));
        let plan = manager
            .mcp_desktop_settings_preview(&request, authorization)
            .map_err(|error| native_error(&error))?;
        self.submit_approval(
            client,
            operation,
            signature,
            action,
            plan.summary(),
            Proposal {
                id: uuid::Uuid::new_v4().to_string(),
                target: "desktop-output-settings".into(),
                revision: plan.generation(),
                evidence: TargetEvidence::DesktopOutputSettings(Arc::new(plan)),
                expires: Instant::now() + Duration::from_secs(120),
            },
        )
    }
}
