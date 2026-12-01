use super::{
    approval::ApprovalAction,
    approval_journal::{CleanupChange, Journal, Phase, Record},
    cleanup_checkpoint::{Checkpoint, TargetOutcome},
    *,
};

fn remembered_row(id: &str) -> Value {
    json!({"id":id,"name":id,"type":"controller","role":"","presence":"offline",
        "hidden":false,"enabled":null,"owner":null,"capture":"unknown","status":"Disconnected",
        "diagnostics":[],"connections":[],"targets":[],"evidence":[],"references":[],
        "firstSeen":1,"lastSeen":2,"observedAt":2,"provider":"controllers","stale":true,
        "forget":{"allowed":true,"reason":"","effect":"Local history"}})
}

#[test]
fn completed_cleanup_receipts_replay_after_cockpit_restart() {
    let root = crate::test_directory();
    let anchor = root.path().join("mcp.json");
    let client = format!("mcp-{}", uuid::Uuid::new_v4());
    let clients = [client.clone()];
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    manager
        .ui_preferences
        .write(
            "remembered",
            0,
            json!({
                "components":[remembered_row("first"),remembered_row("second")],"forgotten":{},
            }),
        )
        .unwrap();
    let native = native_client(&client);
    manager.mcp_authorize_client(&native, true);
    let authorization = manager.mcp_approval_authorization(&native).unwrap();
    let mut before = Tools::new(manager.clone());
    before.enable_durable_approvals(&anchor, Some(&clients));
    let preview = before.call(
        "devices_cleanup_preview",
        json!({"targets":[
            {"kind":"remembered","id":"first"},{"kind":"remembered","id":"second"}
        ]}),
        &client,
    );
    let operation = uuid::Uuid::new_v4().to_string();
    let args = json!({"previewId":preview["data"]["previewId"],"previewHash":preview["data"]["previewHash"],
        "expectedActiveOwner":null,"selectedIds":["remembered:first","remembered:second"],"operationId":operation});
    let (pending, prompt) = before
        .prepare_approval(
            &manager,
            &authorization,
            ApprovalAction::DeviceCleanup,
            &args,
            &client,
        )
        .unwrap();
    assert_eq!(pending["data"]["state"], "awaiting-approval", "{pending}");
    before.decide_approval(
        &manager,
        authorization.clone(),
        &client,
        &operation,
        &prompt.unwrap().proposal,
        true,
        None,
        || {},
        |_, _, _, _, _| unreachable!(),
    );
    let status = |tools: &Tools| {
        tools.call(
            "operation_status",
            json!({"operationId":operation}),
            &client,
        )
    };
    let completed = status(&before);
    assert_eq!(completed["data"]["state"], "completed", "{completed}");
    assert_eq!(
        completed["data"]["result"]["data"]["receipts"],
        json!([
            {"id":"remembered:first","state":"removed"},{"id":"remembered:second","state":"removed"},
        ])
    );
    drop(before);

    let mut restarted = Tools::new(manager.clone());
    restarted.enable_durable_approvals(&anchor, Some(&clients));
    assert_eq!(status(&restarted), completed);
    assert_eq!(
        restarted
            .prepare_approval(
                &manager,
                &authorization,
                ApprovalAction::DeviceCleanup,
                &args,
                &client
            )
            .unwrap()
            .0,
        completed["data"]["result"]
    );
    assert_eq!(
        manager.ui_preferences.read("remembered").unwrap().revision,
        3
    );
}

#[test]
fn interrupted_cleanup_recovers_only_the_in_flight_target_as_uncertain() {
    let root = crate::test_directory();
    let anchor = root.path().join("mcp.json");
    let client = format!("mcp-{}", uuid::Uuid::new_v4());
    let clients = [client.clone()];
    let operation = uuid::Uuid::new_v4().to_string();
    let proposal = uuid::Uuid::new_v4().to_string();
    let ids = [
        "remembered:committed",
        "remembered:in-flight",
        "remembered:pending",
    ];
    let args = json!({"previewId":uuid::Uuid::new_v4(),"previewHash":format!("sha256:{}", "a".repeat(64)),
        "expectedActiveOwner":null,"selectedIds":ids,"operationId":operation});
    let mut journal = Journal::open(&anchor, &clients).unwrap();
    journal
        .insert(Record {
            client: client.clone(),
            operation: operation.clone(),
            signature: digest(&json!(["devices_cleanup_apply", args])),
            proposal: proposal.clone(),
            phase: Phase::Awaiting,
            cleanup: Some(Checkpoint::new(ids.map(str::to_owned).to_vec())),
        })
        .unwrap();
    assert!(journal
        .checkpoint_cleanup(&client, &operation, &proposal, CleanupChange::Begin(0))
        .is_err());
    journal
        .advance(&client, &operation, &proposal, Phase::Executing)
        .unwrap();
    for change in [
        CleanupChange::Begin(0),
        CleanupChange::Settle(0, TargetOutcome::Removed),
        CleanupChange::Begin(1),
    ] {
        journal
            .checkpoint_cleanup(&client, &operation, &proposal, change)
            .unwrap();
    }
    assert!(journal
        .checkpoint_cleanup(&client, &operation, &proposal, CleanupChange::Begin(2))
        .is_err());
    drop(journal);
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let native = native_client(&client);
    manager.mcp_authorize_client(&native, true);
    let auth = manager.mcp_approval_authorization(&native).unwrap();
    let mut restarted = Tools::new(manager.clone());
    restarted.enable_durable_approvals(&anchor, Some(&clients));
    let status = restarted.call(
        "operation_status",
        json!({"operationId":operation}),
        &client,
    );
    assert_eq!(status["data"]["state"], "uncertain", "{status}");
    let result = &status["data"]["result"];
    assert_eq!(result["error"]["code"], "outcome_uncertain");
    assert_eq!(result["data"]["removedCount"], 1);
    assert_eq!(
        result["data"]["receipts"],
        json!([
            {"id":ids[0],"state":"removed"},
            {"id":ids[1],"state":"uncertain","code":"outcome_uncertain"},
            {"id":ids[2],"state":"not-started"},
        ])
    );
    let (replay, prompt) = restarted
        .prepare_approval(
            &manager,
            &auth,
            ApprovalAction::DeviceCleanup,
            &args,
            &client,
        )
        .unwrap();
    assert!(prompt.is_none());
    assert_eq!(replay, *result);
    assert_eq!(
        restarted.call(
            "operation_status",
            json!({"operationId":operation}),
            "other-cleanup-client"
        )["error"]["code"],
        "operation_unknown"
    );
}
