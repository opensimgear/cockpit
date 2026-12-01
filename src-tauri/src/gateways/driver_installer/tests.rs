use super::*;

#[test]
fn installer_tool_requires_approval_and_replays_the_same_native_job() {
    use crate::mcp_tools::{native_client, ApprovalAction, Tools};

    let (_temp, manager, plan, _, _) = fixture();
    let tools = Tools::new(manager.clone());
    let client = "native-driver-installer-tools-test";
    let native = native_client(client);
    manager.mcp_authorize_client(&native, true);
    let authorization = manager.mcp_approval_authorization(&native).unwrap();
    let request = json!({"id":plan.id,"expectedSystemRevision":plan.system,
        "expectedManifestHash":plan.manifest,"expectedActiveOwner":plan.owner,"operationId":plan.operation});
    assert_eq!(
        tools.call("optional_dependency_install", request.clone(), client)["error"]["code"],
        "approval_required"
    );
    let submit = |arguments: &Value| {
        tools.prepare_approval(
            &manager,
            &authorization,
            ApprovalAction::DriverInstall,
            arguments,
            client,
        )
    };
    let (review, prompt) = submit(&request).ok().unwrap();
    let prompt = prompt.unwrap();
    assert_eq!(review["data"]["state"], "awaiting-approval");
    assert!(submit(&request).ok().unwrap().1.is_none());
    tools.decide_approval(
        &manager,
        authorization.clone(),
        client,
        &plan.operation,
        &prompt.proposal,
        true,
        None,
        || {},
        |_, _, _, _, _| Err("unexpected integration action".into()),
    );
    let status = tools.call(
        "operation_status",
        json!({"operationId":plan.operation}),
        client,
    );
    let job = status["data"]["result"]["data"]["jobId"]
        .as_str()
        .expect("submitted job ID");
    assert_eq!(submit(&request).ok().unwrap().0["data"]["jobId"], job);
    let mut conflicting = request;
    conflicting["id"] = json!("hidhide");
    assert_eq!(
        submit(&conflicting).err().unwrap()["error"]["code"],
        "operation_conflict"
    );

    let settle = (0..100)
        .find_map(|_| {
            let receipt = manager
                .driver_install_read(job, Some(&authorization))
                .unwrap();
            if receipt["phase"] == "preflight" {
                std::thread::sleep(std::time::Duration::from_millis(5));
                None
            } else {
                Some(receipt)
            }
        })
        .unwrap();
    assert_eq!(settle["phase"], "failed");
    manager.shutdown();
}

fn fixture() -> (
    tempfile::TempDir,
    Arc<GatewayManager>,
    DriverInstallPlan,
    McpAuthorization,
    String,
) {
    let temp = tempfile::tempdir().unwrap();
    let mut manager = GatewayManager::mcp_test_manager();
    manager.profile_native = true;
    manager
        .bind_driver_installer(temp.path().to_owned(), &temp.path().join("dcs.json"))
        .unwrap();
    let client = "native-driver-install-tests".to_owned();
    manager.mcp_authorize_client(&client, true);
    let authorization = manager.mcp_approval_authorization(&client).unwrap();
    let review = manager
        .optional_dependency_installer_review(Some(&authorization))
        .unwrap();
    let package = &review["dependencies"][0];
    let plan = DriverInstallPlan {
        id: "vjoy".into(),
        manifest: package["expectedManifestHash"].as_str().unwrap().into(),
        system: review["expectedSystemRevision"].as_str().unwrap().into(),
        owner: Value::Null,
        operation: uuid::Uuid::new_v4().to_string(),
        signature: "a".repeat(64),
    };
    (temp, Arc::new(manager), plan, authorization, client)
}

#[test]
fn installer_approval_reserves_once_and_retains_native_preflight_failure() {
    let (_temp, manager, plan, authorization, client) = fixture();
    let mut stale = plan.clone();
    stale.manifest = String::new();
    let error = manager
        .driver_install_review(&stale, &authorization)
        .unwrap_err();
    assert!(error.contains("package revision"), "{error}");
    let receipt = manager
        .mcp_approved_driver_install(plan.clone(), authorization.clone(), client.clone())
        .unwrap();
    let job = receipt["jobId"].as_str().unwrap();
    let exact = manager
        .mcp_approved_driver_install(plan, authorization.clone(), client.clone())
        .unwrap();
    assert_eq!(exact["jobId"], job);
    let executed = (0..100)
        .find_map(|_| {
            let receipt = manager
                .driver_install_read(job, Some(&authorization))
                .unwrap();
            if receipt["phase"] == "preflight" {
                std::thread::sleep(std::time::Duration::from_millis(5));
                None
            } else {
                Some(receipt)
            }
        })
        .expect("installer preflight finished");
    assert_eq!(executed["phase"], "failed", "{executed}");
    assert!(executed["message"]
        .as_str()
        .unwrap()
        .contains("Bundled installer is unavailable"));
    assert!(manager
        .driver_install_read("not-a-job", Some(&authorization))
        .is_err());
    assert!(manager
        .driver_install_manual("vjoy")
        .unwrap_err()
        .contains("Bundled installer is unavailable"));
    manager.shutdown();
}

#[test]
fn installer_records_elevation_progress_and_fences_revocation_before_handoff() {
    let (_temp, manager, mut plan, authorization, client) = fixture();
    let package = manager
        .driver_install_review(&plan, &authorization)
        .unwrap();
    for (phase, exit, expected) in [
        (InstallPhase::Completed, 0, "completed"),
        (InstallPhase::RestartRequired, 3010, "restart-required"),
        (InstallPhase::Cancelled, 1223, "cancelled"),
        (InstallPhase::Uncertain, 0, "uncertain"),
    ] {
        plan.operation = uuid::Uuid::new_v4().to_string();
        let (pending, _) = manager
            .reserve_driver_install(&plan, &package, Some((&authorization, &client)))
            .unwrap();
        let job = pending["jobId"].as_str().unwrap();
        assert!(manager.guard_driver_install_idle().is_err());
        let capture = manager.mcp_request(json!({
            "command":"controller_vjoy_debug_open","clientId":client,"slot":1
        }));
        assert!(capture["error"].as_str().unwrap().contains("installer"));
        let receipt = manager
            .run_driver_install_with(
                job,
                &plan,
                Some(&authorization),
                |_, id, consent, installing| {
                    assert_eq!(id, "vjoy");
                    consent().unwrap();
                    assert_eq!(
                        manager
                            .driver_install_read(job, Some(&authorization))
                            .unwrap()["phase"],
                        "awaiting-consent"
                    );
                    if phase != InstallPhase::Cancelled {
                        installing();
                        assert_eq!(
                            manager
                                .driver_install_read(job, Some(&authorization))
                                .unwrap()["phase"],
                            "installing"
                        );
                    }
                    InstallOutcome {
                        phase,
                        exit_code: (phase != InstallPhase::Uncertain).then_some(exit),
                        message: "fixture".into(),
                    }
                },
            )
            .unwrap();
        assert_eq!(receipt["phase"], expected);
    }
    assert!(manager.guard_driver_install_idle().is_err());
    manager.shutdown();

    let (_temp, manager, plan, authorization, client) = fixture();
    let package = manager
        .driver_install_review(&plan, &authorization)
        .unwrap();
    let (pending, _) = manager
        .reserve_driver_install(&plan, &package, Some((&authorization, &client)))
        .unwrap();
    manager.mcp_authorize_client(&client, false);
    let rejected = manager
        .run_driver_install_with(
            pending["jobId"].as_str().unwrap(),
            &plan,
            Some(&authorization),
            |_, _, consent, _| InstallOutcome::failed(consent().unwrap_err()),
        )
        .unwrap();
    assert_eq!(rejected["phase"], "failed");
    assert!(rejected["message"].as_str().unwrap().contains("revoked"));
    manager.shutdown();
}
