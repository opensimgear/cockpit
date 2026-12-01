use super::{
    approval::{ApprovalPrompt, TargetEvidence},
    operation_ledger::Proposal,
    *,
};
use crate::gateways::McpAuthorization;

fn checked_utility_name<'a>(preview: &'a Value, args: &Value) -> Result<&'a str, Value> {
    if preview["expectedActiveOwner"] != args["expectedActiveOwner"] {
        return Err(failure(
            "ownership_conflict",
            "Refresh the active profile owner before opening a configuration utility.",
            false,
        ));
    }
    if preview["eligible"] != true {
        return Err(failure(
            "resource_changed",
            preview["blockedReason"]
                .as_str()
                .unwrap_or("The reviewed configuration utility is unavailable."),
            false,
        ));
    }
    if preview["expectedUtilityHash"] != args["expectedUtilityHash"] {
        return Err(failure(
            "revision_conflict",
            "The installed configuration utility changed. Review it again.",
            false,
        ));
    }
    text(preview, "name")
}

impl Tools {
    pub(super) fn prepare_driver_utility(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::DriverUtility;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let id = text(args, "id")?;
        let preview = manager
            .driver_utility_preview(id, Some(authorization))
            .map_err(|error| native_error(&error))?;
        let hash = text(args, "expectedUtilityHash")?;
        let name = checked_utility_name(&preview, args)?.to_owned();
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: id.into(),
            revision: 0,
            evidence: TargetEvidence::DriverUtility {
                hash: hash.into(),
                owner: args["expectedActiveOwner"].clone(),
            },
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal)
    }

    pub(super) fn driver_utility_result(response: Value) -> Value {
        let receipt = match native_result(response, Some("driverUtility")) {
            Ok(receipt) => receipt,
            Err(error) => return error,
        };
        if receipt["launched"] == true {
            return json!({"ok":true,"data":receipt});
        }
        if receipt["status"] == "cancelled" || receipt["state"] == "cancelled" {
            let mut result = failure(
                "approval_cancelled",
                "Windows cancelled elevation for the configuration utility.",
                false,
            );
            result["data"] = receipt;
            return result;
        }
        failure(
            "outcome_uncertain",
            "Cockpit could not confirm the configuration utility launch.",
            false,
        )
    }
}

#[cfg(test)]
#[test]
fn driver_utility_approval_checks_exact_review_and_distinguishes_elevation_cancellation() {
    let args = json!({"expectedActiveOwner":null,"expectedUtilityHash":"sha256:fixture"});
    let preview = json!({"name":"vJoy configuration","eligible":true,
        "expectedActiveOwner":null,"expectedUtilityHash":"sha256:fixture"});
    assert_eq!(
        checked_utility_name(&preview, &args).unwrap(),
        "vJoy configuration"
    );
    for (field, value, code) in [
        ("expectedActiveOwner", json!({}), "ownership_conflict"),
        ("eligible", json!(false), "resource_changed"),
        (
            "expectedUtilityHash",
            json!("different"),
            "revision_conflict",
        ),
    ] {
        let mut changed = preview.clone();
        changed[field] = value;
        assert_eq!(
            checked_utility_name(&changed, &args).unwrap_err()["error"]["code"],
            code
        );
    }
    let result = |receipt| {
        Tools::driver_utility_result(json!({"ok":true,"state":{"driverUtility":receipt}}))
    };
    assert_eq!(
        result(json!({"launched":true,"status":"launched"}))["ok"],
        true
    );
    let cancelled = result(json!({"launched":false,"status":"cancelled"}));
    assert_eq!(cancelled["error"]["code"], "approval_cancelled");
    assert_eq!(cancelled["data"]["launched"], false);
    assert_eq!(result(json!({}))["error"]["code"], "outcome_uncertain");
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let client = "driver-configuration-fixture";
    let native = native_client(client);
    manager.mcp_authorize_client(&native, true);
    let authority = manager.mcp_approval_authorization(&native).unwrap();
    let request = json!({"id":"vjoy","operationId":uuid::Uuid::new_v4(),
        "expectedUtilityHash":format!("sha256:{}","0".repeat(64)),"expectedActiveOwner":null});
    assert_eq!(
        tools.call("optional_driver_utility_open", request.clone(), client)["error"]["code"],
        "approval_required"
    );
    assert_eq!(
        tools
            .prepare_approval(
                &manager,
                &authority,
                ApprovalAction::DriverUtility,
                &request,
                client
            )
            .err()
            .unwrap()["error"]["code"],
        "resource_changed"
    );
}
