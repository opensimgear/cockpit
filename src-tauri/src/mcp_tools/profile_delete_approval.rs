use super::{operation_ledger::Proposal, *};
use crate::gateways::McpAuthorization;

pub(crate) struct DeletePrompt {
    pub(crate) operation: String,
    pub(crate) proposal: String,
    pub(crate) profile: String,
    pub(crate) name: String,
    pub(crate) revision: u64,
}

impl Tools {
    pub(crate) fn prepare_profile_delete(
        &self,
        args: &Value,
        client: &str,
    ) -> Result<(Value, Option<DeletePrompt>), Value> {
        Self::validate_call("profile_delete", args, client)?;
        let operation = text(args, "operationId")?;
        let profile = text(args, "id")?;
        if !canonical_uuid(operation) || !canonical_uuid(profile) {
            return Err(failure(
                "invalid_arguments",
                "Use canonical lowercase UUIDs for id and operationId.",
                false,
            ));
        }
        let revision = args["expectedRevision"].as_u64().ok_or_else(|| {
            failure(
                "invalid_arguments",
                "A saved profile revision is required.",
                false,
            )
        })?;
        let signature = digest(&json!(["profile_delete", profile, revision]));
        if let Some(reply) = self
            .ledger
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .replay(client, operation, &signature)?
        {
            return Ok((reply, None));
        }
        if profile == osg_profiles::DEFAULT_PROFILE_ID {
            return Err(failure(
                "invalid_arguments",
                "The Default profile cannot be deleted.",
                false,
            ));
        }
        let data = self.native(
            "profile_assignments_get",
            json!({"id":profile}),
            client,
            Some("profiles"),
        )?;
        let document = &data["document"];
        if document["id"] != profile || document["revision"] != revision {
            return Err(failure(
                "revision_conflict",
                "The saved profile changed. Read its current revision before requesting approval.",
                false,
            ));
        }
        let name = text(document, "name")?.to_owned();
        let state = self.native("profile_status", json!({}), client, Some("profiles"))?;
        let owner = state["profileSession"]
            .get("owner")
            .cloned()
            .ok_or_else(|| {
                failure(
                    "native_rejected",
                    "The active profile owner could not be verified.",
                    false,
                )
            })?;
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            profile: profile.into(),
            revision,
            owner,
            expires: Instant::now() + Duration::from_secs(120),
        };
        let prompt = DeletePrompt {
            operation: operation.into(),
            proposal: proposal.id.clone(),
            profile: profile.into(),
            name,
            revision,
        };
        let (reply, fresh) = self
            .ledger
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .submit(client, operation, signature, proposal)?;
        Ok((reply, fresh.then_some(prompt)))
    }

    pub(crate) fn retire_approvals(&self, client: &str) {
        self.ledger
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retire_approvals(client);
    }

    pub(crate) fn retire_delete_proposal(
        &self,
        client: &str,
        operation: &str,
        proposal: &str,
        busy: bool,
    ) -> Value {
        self.ledger
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retire_proposal(client, operation, proposal, busy)
    }

    pub(crate) fn decide_profile_delete(
        &self,
        manager: &GatewayManager,
        authorization: McpAuthorization,
        client: &str,
        operation: &str,
        proposal_id: &str,
        approved: bool,
    ) {
        let proposal = self
            .ledger
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .decide(client, operation, proposal_id, approved);
        let Some(proposal) = proposal else {
            return;
        };
        let response = manager.mcp_approved_profile_delete(
            json!({"command":"profile_delete","clientId":native_client(client),"id":proposal.profile,"expectedRevision":proposal.revision}),
            proposal.owner,
            authorization.valid_until(proposal.expires),
        );
        let mut result = match native_result(response, Some("profiles")) {
            Ok(data) => json!({"ok":true,"data":data}),
            Err(error) => error,
        };
        result["operationId"] = json!(operation);
        self.ledger
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .finish_approval(client, operation, &result);
    }
}
