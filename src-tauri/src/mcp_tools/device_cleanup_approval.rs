use super::device_cleanup_batch::Batch;
use super::{
    approval::{ApprovalPrompt, TargetEvidence},
    operation_ledger::Proposal,
    *,
};
use crate::gateways::McpAuthorization;
use std::collections::BTreeSet;

impl Tools {
    pub(super) fn prepare_device_cleanup_approval(
        &self,
        args: &Value,
        client: &str,
        operation: &str,
    ) -> Result<(Value, Option<ApprovalPrompt>), Value> {
        let action = ApprovalAction::DeviceCleanup;
        let signature = digest(&json!([action.tool(), args]));
        if let Some(reply) =
            self.with_ledger(|ledger| ledger.replay(client, operation, &signature))?
        {
            return Ok((reply, None));
        }
        let preview_id = text(args, "previewId")?;
        if !canonical_uuid(preview_id) {
            return Err(failure(
                "invalid_arguments",
                "Provide a canonical cleanup preview ID.",
                false,
            ));
        }
        let now = Instant::now();
        let (preview, expires) = self
            .cleanup_previews
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .lookup_with_expiry(client, preview_id, text(args, "previewHash")?, now)?;
        let ids = args["selectedIds"]
            .as_array()
            .expect("validated cleanup selection");
        let selected = ids
            .iter()
            .map(|id| id.as_str().expect("validated cleanup ID"))
            .collect::<BTreeSet<_>>();
        if selected.len() != ids.len() {
            return Err(failure(
                "invalid_arguments",
                "Select each cleanup target once.",
                false,
            ));
        }
        if args["selectedIds"].to_string().len() > MAX_OPERATION_REPLY - 8 * 1024 {
            return Err(failure(
                "invalid_arguments",
                "Select fewer cleanup targets so their receipts can be retained.",
                false,
            ));
        }
        let entries = preview["targets"]
            .as_array()
            .expect("stored cleanup targets")
            .iter()
            .filter(|entry| entry["id"].as_str().is_some_and(|id| selected.contains(id)))
            .cloned()
            .collect::<Vec<_>>();
        if entries.len() != selected.len() {
            return Err(failure(
                "invalid_arguments",
                "Select only targets in the exact cleanup preview.",
                false,
            ));
        }
        if entries.iter().any(|entry| entry["eligible"] != true) {
            return Err(failure(
                "resource_changed",
                "Select only eligible targets from the cleanup preview.",
                false,
            ));
        }
        let owner = args["expectedActiveOwner"].clone();
        let state = self.native("profile_status", json!({}), client, Some("profiles"))?;
        if state["profileSession"].get("owner") != Some(&owner) {
            return Err(failure(
                "ownership_conflict",
                "The active profile owner changed. Review cleanup again.",
                false,
            ));
        }
        let mut summary = format!("{} targets selected for cleanup", entries.len());
        for entry in &entries {
            summary.push_str(&format!(
                "\n{}\n{}",
                entry["id"].as_str().unwrap(),
                entry["effect"].as_str().unwrap_or("")
            ));
            if let Some(count) = entry["evidence"]["removedCount"].as_u64() {
                summary.push_str(&format!(" {count} local history entries will be removed."));
            }
        }
        if Instant::now() >= expires {
            return Err(failure(
                "preview_expired",
                "Review the current devices again.",
                false,
            ));
        }
        let proposal = Proposal {
            id: uuid::Uuid::new_v4().to_string(),
            target: preview_id.into(),
            revision: entries.len() as u64,
            evidence: TargetEvidence::DeviceCleanup(Arc::new(Batch::new(entries, owner))),
            expires: expires.min(now + Duration::from_secs(120)),
        };
        self.submit_approval(client, operation, signature, action, summary, proposal)
    }

    pub(super) fn execute_device_cleanup(
        &self,
        manager: &Arc<GatewayManager>,
        batch: &Batch,
        authorization: McpAuthorization,
        client: &str,
        operation: &str,
        proposal: &str,
    ) -> Value {
        let native_client = native_client(client);
        let mut context = crate::gateways::CleanupExecution::default();
        batch.run_checkpointed(
            |entry, owner| {
                let response = manager.mcp_approved_device_cleanup_target(
                    entry,
                    owner,
                    &native_client,
                    authorization.clone(),
                    &mut context,
                );
                native_result(response, None)
            },
            |change| self.checkpoint_cleanup(client, operation, proposal, change),
        )
    }
}

#[cfg(test)]
#[test]
fn cleanup_cancellation_keeps_committed_receipts_and_stops_before_next_target() {
    let tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
    let client = "native-cleanup-cancellation";
    let operation = uuid::Uuid::new_v4().to_string();
    let proposal_id = uuid::Uuid::new_v4().to_string();
    let batch = Arc::new(Batch::new(
        vec![
            json!({"id":"remembered:first"}),
            json!({"id":"remembered:second"}),
        ],
        Value::Null,
    ));
    let proposal = Proposal {
        id: proposal_id.clone(),
        target: uuid::Uuid::new_v4().to_string(),
        revision: 2,
        evidence: TargetEvidence::DeviceCleanup(batch.clone()),
        expires: Instant::now() + Duration::from_secs(60),
    };
    let signature = "cleanup-test";
    tools
        .submit_approval(
            client,
            &operation,
            signature.into(),
            ApprovalAction::DeviceCleanup,
            "Two remembered records".into(),
            proposal,
        )
        .unwrap();
    let (in_flight, entered) = std::sync::mpsc::channel();
    let (resume, finish) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let (tools, operation, proposal_id) = (&tools, &operation, &proposal_id);
        scope.spawn(move || {
            tools.decide_and_execute_approval(client, operation, proposal_id, true, |_| {
                batch.run(|entry, _| {
                    assert_eq!(entry["id"], "remembered:first");
                    in_flight.send(()).unwrap();
                    finish.recv_timeout(Duration::from_secs(3)).unwrap();
                    Ok(Value::Null)
                })
            });
        });
        entered.recv_timeout(Duration::from_secs(3)).unwrap();
        let unauthorized = tools.call(
            "operation_cancel",
            json!({"operationId":operation}),
            "other-cleanup-client",
        );
        assert_eq!(unauthorized["error"]["code"], "operation_unknown");
        let cancel = tools.call("operation_cancel", json!({"operationId":operation}), client);
        assert_eq!(cancel["data"]["state"], "executing");
        assert_eq!(cancel["data"]["cleanup"]["cancellationRequested"], true);
        assert_eq!(cancel["data"]["cleanup"]["receipts"], json!([]));
        resume.send(()).unwrap();
    });
    let terminal = tools.call("operation_status", json!({"operationId":operation}), client);
    assert_eq!(terminal["data"]["state"], "cancelled", "{terminal}");
    let result = &terminal["data"]["result"];
    assert_eq!(result["data"]["removedCount"], 1);
    assert_eq!(
        result["data"]["receipts"],
        json!([
            {"id":"remembered:first","state":"removed"},{"id":"remembered:second","state":"cancelled"},
        ])
    );
    assert_eq!(
        tools
            .with_ledger(|ledger| ledger.replay(client, &operation, signature))
            .unwrap()
            .unwrap(),
        *result
    );
}

#[cfg(test)]
#[test]
fn cleanup_batch_reports_uncertainty_without_replaying_independent_targets() {
    let batch = Batch::new(
        ["removed", "stale", "uncertain", "failed", "still-removed"]
            .into_iter()
            .map(|id| json!({"id":format!("remembered:{id}")}))
            .collect(),
        Value::Null,
    );
    let result = batch.run(|entry, _| match entry["id"].as_str().unwrap() {
        "remembered:stale" => Err(failure("revision_conflict", "Target changed.", false)),
        "remembered:uncertain" => Err(failure(
            "outcome_uncertain",
            "Target did not respond.",
            false,
        )),
        "remembered:failed" => Err(failure(
            "native_rejected",
            "Native operation failed.",
            false,
        )),
        _ => Ok(Value::Null),
    });
    assert_eq!(result["error"]["code"], "outcome_uncertain");
    assert_eq!(result["data"]["removedCount"], 2);
    let states = result["data"]["receipts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|receipt| receipt["state"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        states,
        ["removed", "stale", "uncertain", "failed", "removed"]
    );
}

#[cfg(test)]
#[test]
fn cleanup_approval_validates_selection_and_replays_distinct_removals() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let client = "native-cleanup-approval-test";
    let native = native_client(client);
    manager.mcp_authorize_client(&native, true);
    let authorization = manager.mcp_approval_authorization(&native).unwrap();
    let row = |id| {
        json!({"id":id,"name":id,"type":"controller","role":"","presence":"offline",
        "hidden":false,"enabled":null,"owner":null,"capture":"unknown","status":"Disconnected",
        "diagnostics":[],"connections":[],"targets":[],"evidence":[],"references":[],
        "firstSeen":1,"lastSeen":2,"observedAt":2,"provider":"controllers","stale":true,
        "forget":{"allowed":true,"reason":"","effect":"Local history"}})
    };
    manager
        .ui_preferences
        .write(
            "remembered",
            0,
            json!({
                "components":[row("first"),row("second")],"forgotten":{},
            }),
        )
        .unwrap();
    let review = tools.call(
        "devices_cleanup_preview",
        json!({"targets":[
            {"kind":"remembered","id":"first"},
            {"kind":"remembered","id":"second"},
            {"kind":"remembered","id":"missing"},
        ]}),
        client,
    );
    assert_eq!(review["ok"], true, "{review}");
    let operation = uuid::Uuid::new_v4().to_string();
    let args = json!({"previewId":review["data"]["previewId"],"previewHash":review["data"]["previewHash"],
        "expectedActiveOwner":null,"selectedIds":["remembered:second","remembered:first"],"operationId":operation});
    let submit = |args: &Value| {
        tools.prepare_approval(
            &manager,
            &authorization,
            ApprovalAction::DeviceCleanup,
            args,
            client,
        )
    };
    for (ids, code) in [
        (
            json!(["remembered:first", "remembered:first"]),
            "invalid_arguments",
        ),
        (json!(["remembered:outside"]), "invalid_arguments"),
        (json!(["remembered:missing"]), "resource_changed"),
    ] {
        let mut invalid = args.clone();
        invalid["selectedIds"] = ids;
        assert_eq!(submit(&invalid).err().unwrap()["error"]["code"], code);
    }
    let mut invalid = args.clone();
    invalid["previewHash"] = json!(format!("sha256:{}", "a".repeat(64)));
    assert_eq!(
        submit(&invalid).err().unwrap()["error"]["code"],
        "resource_changed"
    );
    let mut invalid = args.clone();
    invalid["expectedActiveOwner"] = json!({"session":uuid::Uuid::new_v4(),
        "generation":1,"profileId":uuid::Uuid::new_v4(),"profileRevision":1,"gameId":null});
    assert_eq!(
        submit(&invalid).err().unwrap()["error"]["code"],
        "ownership_conflict"
    );
    assert_eq!(
        tools.call("devices_cleanup_apply", args.clone(), client)["error"]["code"],
        "approval_required"
    );
    let (pending, prompt) = submit(&args).unwrap();
    let prompt = prompt.unwrap();
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    assert!(prompt.name.contains("remembered:first"));
    assert!(prompt.name.contains("remembered:second"));
    let native_revision = || manager.ui_preferences.read("remembered").unwrap().revision;
    assert_eq!(native_revision(), 1);
    tools.decide_approval(
        &manager,
        authorization.clone(),
        client,
        &operation,
        &prompt.proposal,
        true,
        None,
        || {},
        |_, _, _, _, _| unreachable!(),
    );
    let receipt = tools.call("operation_status", json!({"operationId":operation}), client);
    assert_eq!(receipt["data"]["state"], "completed", "{receipt}");
    assert_eq!(
        receipt["data"]["result"]["data"]["receipts"],
        json!([
            {"id":"remembered:first","state":"removed"},{"id":"remembered:second","state":"removed"},
        ])
    );
    assert_eq!(submit(&args).unwrap().0, receipt["data"]["result"]);
    assert_eq!(native_revision(), 3);
    assert!(
        manager.ui_preferences.read("remembered").unwrap().value["components"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
