use super::*;

#[test]
fn all_cancellation_tools_have_reserved_admission() {
    for tool in catalogue() {
        let name = tool["name"].as_str().unwrap();
        if name.split('_').any(|part| matches!(part, "cancel" | "abort")) {
            assert!(is_urgent(name), "{name} cannot wait behind ordinary work");
            assert!(is_mutation(name), "{name} still needs a write credential");
        }
    }
}

#[test]
fn profile_stop_retains_a_receipt_when_regular_clients_and_operations_are_full() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let first = "regular-0";
    let overflow = "urgent-only";
    for client in [first, overflow] {
        manager.mcp_authorize_client(&native_client(client), true);
    }
    tools.with_ledger(|ledger| {
        for index in 0..MAX_CLIENTS {
            let client = format!("regular-{index}");
            let count = if index == 0 { MAX_OPERATIONS } else { 1 };
            for operation in 0..count {
                assert!(matches!(
                    ledger.begin(&client, &operation.to_string(), "fixture".into()),
                    Ok(Admission::Fresh)
                ));
            }
        }
    });

    for client in [first, overflow] {
        let operation = uuid::Uuid::new_v4().to_string();
        let args = json!({"operationId":operation});
        let stopped = tools.call("profile_stop", args.clone(), client);
        assert_eq!(stopped["ok"], true, "{client}: {stopped}");
        assert_eq!(tools.call("profile_stop", args.clone(), client), stopped);
        let receipt = tools.call("operation_status", args.clone(), client);
        assert_eq!(receipt["data"]["state"], "completed", "{receipt}");
        let changed = tools.call("profile_recover", args, client);
        assert_eq!(changed["error"]["code"], "operation_conflict", "{changed}");
        let regular = tools.call(
            "profile_create",
            json!({
                "operationId":uuid::Uuid::new_v4(), "name":"New profile"
            }),
            client,
        );
        assert_eq!(regular["error"]["code"], "capacity", "{regular}");
    }
}

#[test]
fn assistant_stop_remains_observable_after_retiring_a_full_run() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let client = format!("{ASSISTANT_RUN_PREFIX}{}", uuid::Uuid::new_v4());
    manager.mcp_authorize_client(&native_client(&client), true);
    tools.start_assistant_run(&client);
    tools.with_ledger(|ledger| {
        for operation in 0..MAX_OPERATIONS {
            assert!(matches!(
                ledger.begin(&client, &operation.to_string(), "fixture".into()),
                Ok(Admission::Fresh)
            ));
        }
    });
    let operation = uuid::Uuid::new_v4();
    let args = json!({"operationId":operation});
    let result = tools.call("profile_stop", args, &client);
    assert_eq!(result["ok"], true, "{result}");
    tools.retire_assistant_run(&client, true);
    let retained = tools
        .assistant_operation_receipt(&client, operation)
        .unwrap();
    assert_eq!(retained.phase, OperationPhase::Completed);
    let late = tools.call(
        "profile_stop",
        json!({
            "operationId":uuid::Uuid::new_v4()
        }),
        &client,
    );
    assert_eq!(late["error"]["code"], "access_denied");
}
