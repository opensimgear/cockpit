
use super::super::approval_journal::Record;
use super::*;

#[test]
fn expired_approval_retains_terminal_identity_after_reopening_journal() {
    for observer in [
        "status",
        "replay",
        "deadline",
        "review",
        "decision",
        "prepare",
        "conditional",
        "cancel",
    ] {
        let root = crate::test_directory();
        let path = root.path().join("mcp-v1.json");
        let manager = Arc::new(GatewayManager::mcp_test_manager());
        let client = format!("mcp-{}", uuid::Uuid::new_v4());
        let clients = [client.clone()];
        let operation = uuid::Uuid::new_v4().to_string();
        let proposal = uuid::Uuid::new_v4().to_string();
        let tool = if observer == "prepare" {
            "activity_clear"
        } else {
            "activity_settings_save"
        };
        let args = if observer == "prepare" {
            json!({"operationId":operation})
        } else {
            json!({"operationId":operation,"retentionDays":14})
        };
        let signature = digest(&json!([tool, args]));
        let read = |tools: &Tools| tools.call("activity_settings_get", json!({}), &client);
        let mut tools = Tools::new(manager.clone());
        tools.enable_durable_approvals(&path, Some(&clients));
        let before = read(&tools);
        let (pending, _) = tools
            .submit_approval(
                &client,
                &operation,
                signature,
                if observer == "prepare" {
                    ApprovalAction::ActivityClear
                } else {
                    ApprovalAction::ActivityRetention
                },
                "Activity retention".into(),
                operation_ledger::Proposal {
                    id: proposal.clone(),
                    target: "activity-retention".into(),
                    revision: 1,
                    evidence: if observer == "prepare" {
                        approval::TargetEvidence::ActivityClear
                    } else {
                        approval::TargetEvidence::ActivityRetention { days: 14 }
                    },
                    expires: Instant::now(),
                },
            )
            .unwrap();
        assert_eq!(pending["data"]["state"], "awaiting-approval");
        let identity = json!({"operationId":operation});
        match observer {
            "status" => {
                tools.call("operation_status", identity.clone(), &client);
            }
            "replay" => {
                tools.call("activity_settings_save", args.clone(), &client);
            }
            "deadline" => {
                assert_eq!(
                    tools.retain_expired_operation(&client, &operation),
                    Ok(true)
                );
            }
            "review" => {
                assert!(!tools.approval_pending(&client, &operation, &proposal));
            }
            "decision" => {
                tools.decide_and_execute_approval(&client, &operation, &proposal, true, |_| {
                    panic!("An expired approval must never execute")
                })
            }
            "cancel" => {
                tools.call("operation_cancel", identity.clone(), &client);
            }
            _ => {
                let native = native_client(&client);
                manager.mcp_authorize_client(&native, true);
                let authority = manager.mcp_approval_authorization(&native).unwrap();
                if observer == "prepare" {
                    tools
                        .prepare_approval(
                            &manager,
                            &authority,
                            ApprovalAction::ActivityClear,
                            &args,
                            &client,
                        )
                        .unwrap();
                } else {
                    tools
                        .prepare_conditional_approval(
                            &manager,
                            &authority,
                            ApprovalAction::ActivityRetention,
                            &args,
                            &client,
                        )
                        .unwrap();
                }
            }
        }
        // Inspect the persisted phase before any later status observer could
        // repair a missing checkpoint from the first boundary under test.
        assert_eq!(
            Journal::open(&path, &clients).unwrap().records()[0].phase,
            Phase::Expired,
            "{observer}"
        );
        let expired = tools.call("operation_status", identity.clone(), &client);
        assert_eq!(expired["data"]["state"], "expired", "{expired}");
        assert_eq!(expired["data"]["proposalId"], proposal);
        assert_eq!(read(&tools), before);
        drop(tools);

        let mut reopened = Tools::new(manager);
        reopened.enable_durable_approvals(&path, Some(&clients));
        let recovered = reopened.call("operation_status", identity, &client);
        assert_eq!(recovered["data"]["state"], "expired", "{recovered}");
        assert_eq!(recovered["data"]["proposalId"], proposal);
        assert_eq!(recovered["data"]["operationId"], operation);
        let replay = if observer == "prepare" {
            let native = native_client(&client);
            let manager = GatewayManager::mcp_test_manager();
            manager.mcp_authorize_client(&native, true);
            let authority = manager.mcp_approval_authorization(&native).unwrap();
            reopened
                .prepare_approval(
                    &manager,
                    &authority,
                    ApprovalAction::ActivityClear,
                    &args,
                    &client,
                )
                .unwrap()
                .0
        } else {
            reopened.call(tool, args, &client)
        };
        assert_eq!(replay["error"]["code"], "approval_expired", "{replay}");
        assert_eq!(read(&reopened), before);
    }
}

#[test]
fn failed_expiry_checkpoint_rejects_receipts_and_never_executes() {
    let root = crate::test_directory();
    let path = root.path().join("mcp.json");
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let client = format!("mcp-{}", uuid::Uuid::new_v4());
    let clients = [client.clone()];
    let operation = uuid::Uuid::new_v4().to_string();
    let proposal = uuid::Uuid::new_v4().to_string();
    let args = json!({"operationId":operation,"retentionDays":14});
    let mut tools = Tools::new(manager);
    tools.enable_durable_approvals(&path, Some(&clients));
    let before = tools.call("activity_settings_get", json!({}), &client);
    tools
        .submit_approval(
            &client,
            &operation,
            digest(&json!(["activity_settings_save", args])),
            ApprovalAction::ActivityRetention,
            "Activity retention".into(),
            operation_ledger::Proposal {
                id: proposal.clone(),
                target: "activity-retention".into(),
                revision: 1,
                evidence: approval::TargetEvidence::ActivityRetention { days: 14 },
                expires: Instant::now(),
            },
        )
        .unwrap();
    // A competing persisted revision forces the real repository CAS save
    // to fail; no database-error hook or in-memory journal substitution.
    let mut competing = Journal::open(&path, &clients).unwrap();
    competing
        .advance(&client, &operation, &proposal, Phase::Stale)
        .unwrap();
    for name in [
        "operation_status",
        "operation_cancel",
        "activity_settings_save",
    ] {
        let reply = tools.call(
            name,
            if name == "activity_settings_save" {
                args.clone()
            } else {
                json!({"operationId":operation})
            },
            &client,
        );
        assert_eq!(
            reply["error"]["code"], "operation_store_unavailable",
            "{reply}"
        );
    }
    assert!(!tools.approval_pending(&client, &operation, &proposal));
    tools.decide_and_execute_approval(&client, &operation, &proposal, true, |_| {
        panic!("Failed persistence must not execute a proposal")
    });
    let conflict = tools.call(
        "activity_settings_save",
        json!({"operationId":operation,"retentionDays":30}),
        &client,
    );
    assert_eq!(
        conflict["error"]["code"], "operation_conflict",
        "{conflict}"
    );
    let different = tools.call(
        "profile_create",
        json!({"operationId":operation,"name":"Different workflow"}),
        &client,
    );
    assert_eq!(
        different["error"]["code"], "operation_conflict",
        "{different}"
    );
    assert_eq!(
        tools.call("activity_settings_get", json!({}), &client),
        before
    );
    let urgent = tools.call(
        "profile_stop",
        json!({"operationId":uuid::Uuid::new_v4()}),
        &client,
    );
    assert_eq!(urgent["ok"], true, "{urgent}");
    // Even a supplied expired ID cannot turn an unrelated read into a
    // journal operation. Keep the journal locked to detect that regression
    // without letting a failed assertion strand a blocked worker.
    let unrelated_args = json!({"operationId":operation});
    let expected = tools.call("activity_settings_get", unrelated_args.clone(), &client);
    let journal = tools
        .approval_journal
        .as_ref()
        .unwrap()
        .as_ref()
        .unwrap()
        .lock()
        .unwrap();
    std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::channel();
        let tools = &tools;
        let client = &client;
        let worker = scope.spawn(move || {
            let reply = tools.call("activity_settings_get", unrelated_args, client);
            let stop = tools.call(
                "profile_stop",
                json!({"operationId":uuid::Uuid::new_v4()}),
                client,
            );
            assert_eq!(stop["ok"], true, "{stop}");
            send.send(reply.clone()).unwrap();
            reply
        });
        let observed = receive.recv_timeout(Duration::from_secs(2));
        drop(journal);
        let joined = worker.join().unwrap();
        assert_eq!(observed.unwrap(), expected);
        assert_eq!(joined, expected);
    });
}

#[test]
fn concurrent_expiry_observers_keep_one_durable_terminal_identity() {
    let root = crate::test_directory();
    let path = root.path().join("mcp.json");
    let client = format!("mcp-{}", uuid::Uuid::new_v4());
    let clients = [client.clone()];
    let operation = uuid::Uuid::new_v4().to_string();
    let proposal = uuid::Uuid::new_v4().to_string();
    let args = json!({"operationId":operation,"retentionDays":14});
    let mut tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
    tools.enable_durable_approvals(&path, Some(&clients));
    tools
        .submit_approval(
            &client,
            &operation,
            digest(&json!(["activity_settings_save", args])),
            ApprovalAction::ActivityRetention,
            "Activity retention".into(),
            operation_ledger::Proposal {
                id: proposal.clone(),
                target: "activity-retention".into(),
                revision: 1,
                evidence: approval::TargetEvidence::ActivityRetention { days: 14 },
                expires: Instant::now(),
            },
        )
        .unwrap();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    tools.call(
                        "operation_status",
                        json!({"operationId":operation}),
                        &client,
                    )
                })
            })
            .collect();
        for worker in workers {
            let receipt = worker.join().unwrap();
            assert_eq!(receipt["data"]["state"], "expired", "{receipt}");
            assert_eq!(receipt["data"]["proposalId"], proposal);
        }
    });
    let persisted = Journal::open(&path, &clients).unwrap();
    assert_eq!(persisted.records().len(), 1);
    assert_eq!(persisted.records()[0].phase, Phase::Expired);
    assert_eq!(
        tools.call("activity_settings_get", json!({}), &client)["data"]["retentionDays"],
        7
    );
}

#[test]
fn interrupted_durable_approval_recovers_as_uncertain_without_new_dispatch() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let client = format!("mcp-{}", uuid::Uuid::new_v4());
    let clients = [client.clone()];
    let operation = uuid::Uuid::new_v4().to_string();
    let proposal = uuid::Uuid::new_v4().to_string();
    let args = json!({"operationId":operation,"retentionDays":14});
    let signature = digest(&json!(["activity_settings_save", args]));
    let mut before = Journal::open(&path, &clients).unwrap();
    before
        .insert(Record {
            client: client.clone(),
            operation: operation.clone(),
            signature,
            proposal: proposal.clone(),
            phase: Phase::Awaiting,
            cleanup: None,
        })
        .unwrap();
    before
        .advance(&client, &operation, &proposal, Phase::Executing)
        .unwrap();
    drop(before);

    let mut tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
    tools.enable_durable_approvals(&path, Some(&clients));
    let receipt = tools.call(
        "operation_status",
        json!({"operationId":operation}),
        &client,
    );
    assert_eq!(receipt["data"]["state"], "uncertain");
    assert_eq!(receipt["data"]["proposalId"], proposal);
    let replay = tools.call("activity_settings_save", args, &client);
    assert_eq!(replay["error"]["code"], "outcome_uncertain");
    assert_eq!(
        tools.call("activity_settings_get", json!({}), &client)["data"]["retentionDays"],
        7
    );
}

#[test]
fn unavailable_approval_history_rejects_writes_and_keeps_profiles_stoppable() {
    let root = crate::test_directory();
    let mut tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
    tools.enable_durable_approvals(&root.path().join("mcp-v1.json"), None);
    let client = format!("mcp-{}", uuid::Uuid::new_v4());
    let operation = || uuid::Uuid::new_v4().to_string();
    let denied = tools.call(
        "profile_create",
        json!({"name":"Unavailable journal","operationId":operation()}),
        &client,
    );
    assert_eq!(denied["error"]["code"], "operation_store_unavailable");
    let stop = tools.call("profile_stop", json!({"operationId":operation()}), &client);
    assert_eq!(stop["ok"], true, "{stop}");
}
