use super::{
    approval::{ApprovalPrompt, TargetEvidence},
    operation_ledger::Proposal,
    *,
};
use crate::gateways::McpAuthorization;

impl Tools {
    pub(super) fn prepare_profile_reset(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::ProfileReset;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let preview = manager
            .profile_library_reset_preview(Some(authorization))
            .map_err(|error| native_error(&error))?;
        if preview["expectedActiveOwner"] != args["expectedActiveOwner"] {
            return Err(failure(
                "ownership_conflict",
                "Refresh the profile owner before requesting a library reset.",
                false,
            ));
        }
        if preview["eligible"] != true {
            return Err(failure("resource_changed", "The profile library cannot be reset while runtime ownership or recovery is active.", false));
        }
        let hash = text(args, "expectedLibraryHash")?;
        if preview["expectedLibraryHash"] != hash {
            return Err(failure(
                "revision_conflict",
                "The profile library changed. Review the reset again.",
                false,
            ));
        }
        let count = preview["profileCount"].as_u64().ok_or_else(|| {
            failure(
                "invalid_native_result",
                "Cockpit did not return the saved profile count.",
                false,
            )
        })?;
        let mut summary = format!("Replace {count} saved profiles with Default");
        if let (Some(assignments), Some(pins)) = (
            preview["localAssignmentCount"].as_u64(),
            preview["virtualSlotPinCount"].as_u64(),
        ) {
            summary.push_str(&format!(
                "\nClear {assignments} local assignments and {pins} virtual slot pins"
            ));
        }
        for profile in preview["profiles"].as_array().into_iter().flatten() {
            if let Some(name) = profile["name"].as_str() {
                summary.push('\n');
                summary.extend(
                    name.chars()
                        .map(|ch| if ch.is_control() { ' ' } else { ch }),
                );
            }
        }
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: "profile-library".into(),
            revision: count,
            evidence: TargetEvidence::ProfileReset {
                hash: hash.into(),
                owner: args["expectedActiveOwner"].clone(),
            },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, summary, proposal)
    }
}

#[cfg(test)]
#[test]
fn profile_reset_binds_desktop_approval_to_saved_library_and_replays() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let client = "native-profile-reset-fixture";
    let native = native_client(client);
    manager.mcp_authorize_client(&native, true);
    let authority = manager.mcp_approval_authorization(&native).unwrap();
    let call = |name, args| tools.call(name, args, client);
    let profile = call(
        "profile_create",
        json!({
            "name":"Reset approval fixture","operationId":uuid::Uuid::new_v4()
        }),
    )["data"]["document"]
        .clone();
    assert!(profile["id"].is_string(), "{profile}");
    let preview = || call("profile_reset_preview", json!({}));
    let request = |review: &Value| {
        json!({"expectedLibraryHash":review["data"]["expectedLibraryHash"],
        "expectedActiveOwner":null,"operationId":uuid::Uuid::new_v4()})
    };
    let submit = |args: &Value| {
        tools.prepare_approval(
            &manager,
            &authority,
            ApprovalAction::ProfileReset,
            args,
            client,
        )
    };
    let decide = |args: &Value, proposal: ApprovalPrompt, approved| {
        tools.decide_approval(
            &manager,
            authority.clone(),
            client,
            args["operationId"].as_str().unwrap(),
            &proposal.proposal,
            approved,
            None,
            || {},
            |_, _, _, _, _| unreachable!(),
        )
    };
    let status = |args: &Value| {
        call(
            "operation_status",
            json!({"operationId":args["operationId"]}),
        )
    };
    let observed = preview();
    assert_eq!(observed["data"]["profileCount"], 2, "{observed}");
    let original = request(&observed);
    assert_eq!(
        call("profile_reset", original.clone())["error"]["code"],
        "approval_required"
    );
    let rejected = request(&observed);
    let (_, prompt) = submit(&rejected).unwrap();
    decide(&rejected, prompt.unwrap(), false);
    assert_eq!(status(&rejected)["data"]["state"], "rejected");
    assert_eq!(preview(), observed);
    let (_, prompt) = submit(&original).unwrap();
    let renamed = call(
        "profile_rename",
        json!({"id":profile["id"],"expectedRevision":profile["revision"],
        "name":"New saved revision","operationId":uuid::Uuid::new_v4()}),
    );
    assert_eq!(renamed["ok"], true, "{renamed}");
    decide(&original, prompt.unwrap(), true);
    assert_eq!(status(&original)["data"]["state"], "stale");
    assert_eq!(preview()["data"]["profileCount"], 2);
    let current = request(&preview());
    let (awaiting, prompt) = submit(&current).unwrap();
    assert_eq!(awaiting["data"]["state"], "awaiting-approval");
    let prompt = prompt.unwrap();
    assert!(prompt.name.contains("New saved revision"));
    decide(&current, prompt, true);
    let completed = status(&current);
    assert_eq!(completed["data"]["state"], "completed", "{completed}");
    assert_eq!(preview()["data"]["profileCount"], 1);
    assert_eq!(submit(&current).unwrap().0, completed["data"]["result"]);
}
