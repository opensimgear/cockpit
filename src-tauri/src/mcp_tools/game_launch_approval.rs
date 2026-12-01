use super::{approval::TargetEvidence, operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn prepare_game_launch(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::GameLaunch;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) = self.with_ledger(|ledger| ledger.replay(client, operation, &signature))? {
            return Ok((reply, None));
        }
        let game_id = text(args, "gameId")?;
        let (revision, summary) = manager.mcp_game_launch_preview(args, authorization)
            .map_err(|error| native_error(&error))?;
        let arguments = select(args, &[
            "gameId", "profileId", "rememberChoice", "expectedActiveOwner", "expectedCandidatesHash",
        ]);
        self.submit_approval(client, operation, signature, action, summary, Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: game_id.into(),
            revision,
            evidence: TargetEvidence::GameLaunch { arguments: Arc::new(arguments) },
            expires: Instant::now() + Duration::from_secs(120),
        })
    }

    pub(super) fn execute_approved_game_launch(
        manager: &GatewayManager,
        authorization: McpAuthorization,
        client: &str,
        mut request: Value,
    ) -> Value {
        request["clientId"] = json!(native_client(client));
        request["command"] = json!("profile_game_launch");
        match native_result(manager.mcp_approved_game_launch(request, authorization), Some("profiles")) {
            Ok(data) => json!({"ok":true,"data":{
                "launch":data["launch"],
                "activationId":data["activationId"],
                "profileSession":select(&data["profileSession"], &["state", "owner"]),
            }}),
            Err(error) => error,
        }
    }
}
