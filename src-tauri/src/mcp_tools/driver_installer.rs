use super::{
    approval::{ApprovalPrompt, TargetEvidence},
    operation_ledger::Proposal,
    *,
};
use crate::gateways::{DriverInstallPlan, McpAuthorization};

impl Tools {
    pub(super) fn prepare_driver_install(
        &self,
        manager: &GatewayManager,
        authorization: &McpAuthorization,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::DriverInstall;
        let plan = DriverInstallPlan {
            id: text(args, "id")?.into(),
            manifest: text(args, "expectedManifestHash")?.into(),
            system: text(args, "expectedSystemRevision")?.into(),
            owner: args["expectedActiveOwner"].clone(),
            operation: operation.into(),
            signature: digest(&json!([action.tool(), args])),
        };
        if let Some(receipt) = manager
            .driver_install_replay(&native_client(client), &plan, authorization)
            .map_err(|error| Self::driver_install_error(&error))?
        {
            let mut reply = Self::driver_install_reply(receipt);
            reply["operationId"] = json!(operation);
            return Ok((reply, None));
        }
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &plan.signature))?
        {
            return Ok((reply, None));
        }
        let package = manager
            .driver_install_review(&plan, authorization)
            .map_err(|error| Self::driver_install_error(&error))?;
        let name = format!("{} {}", text(&package, "name")?, text(&package, "version")?);
        let signature = plan.signature.clone();
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: plan.id.clone(),
            revision: 0,
            evidence: TargetEvidence::DriverInstall(Arc::new(plan)),
            expires: Instant::now() + Duration::from_secs(120),
        };
        self.submit_approval(client, operation, signature, action, name, proposal)
    }

    pub(super) fn driver_install_error(error: &str) -> Value {
        if error.contains("owner changed") {
            return failure("ownership_conflict", error, false);
        }
        if error.contains("already running") {
            return failure("busy", error, true);
        }
        if error.contains("reserved with different contents") {
            return failure("operation_conflict", error, false);
        }
        native_error(error)
    }

    pub(super) fn driver_install_reply(mut receipt: Value) -> Value {
        receipt["state"] = if matches!(
            receipt["phase"].as_str(),
            Some("preflight" | "awaiting-consent" | "installing")
        ) {
            json!("pending")
        } else {
            receipt["phase"].clone()
        };
        json!({"ok":true,"data":receipt})
    }
}

#[cfg(test)]
#[test]
fn installer_reply_keeps_child_progress_separate_from_approval_completion() {
    let active = Tools::driver_install_reply(json!({"jobId":"example","phase":"awaiting-consent"}));
    assert_eq!(active["data"]["state"], "pending");
    assert_eq!(active["data"]["phase"], "awaiting-consent");
    let uncertain = Tools::driver_install_reply(json!({"jobId":"example","phase":"uncertain"}));
    assert_eq!(uncertain["data"]["state"], "uncertain");
    let busy = Tools::driver_install_error("An installer is already running.");
    assert_eq!(busy["error"]["code"], "busy");
}
