use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

const CLIENT: &str = "interrupted-operation-client";

#[derive(Default)]
struct InterruptedBackend {
    retention_days: AtomicU64,
    writes: AtomicU64,
}

impl Backend for InterruptedBackend {
    fn request(&self, request: Value) -> Value {
        match request["command"].as_str().unwrap() {
            "activity_settings_save" => {
                self.retention_days.store(request["retentionDays"].as_u64().unwrap(), Ordering::SeqCst);
                self.writes.fetch_add(1, Ordering::SeqCst);
                panic!("private native detail");
            }
            "activity_settings_get" => json!({"ok":true,"state":{
                "activitySettings":{"retentionDays":self.retention_days.load(Ordering::SeqCst)}
            }}),
            command => panic!("Unexpected command {command}"),
        }
    }

    fn guarded(&self, _: Value, _: Value) -> Value {
        panic!("Unexpected guarded request");
    }
}

#[test]
fn interrupted_native_mutation_retains_uncertainty_without_replay() {
    let mut tools = Tools::new(Arc::new(GatewayManager::mcp_test_manager()));
    let backend = Arc::new(InterruptedBackend::default());
    tools.backend = backend.clone();
    let operation = uuid::Uuid::new_v4().to_string();
    let args = json!({"operationId":operation,"retentionDays":14});
    let result = tools.call("activity_settings_save", args.clone(), CLIENT);
    assert_eq!(result["error"]["code"], "outcome_uncertain", "{result}");
    assert_eq!(result["error"]["retryable"], false);
    assert_eq!(result["operationId"], operation);
    let identity = json!({"operationId":operation});
    let status = tools.call("operation_status", identity.clone(), CLIENT);
    assert_eq!(status["data"]["state"], "uncertain", "{status}");
    assert_eq!(status["data"]["result"], result);
    assert!(!status.to_string().contains("private native detail"));
    assert_eq!(tools.call("operation_cancel", identity, CLIENT), status);
    assert_eq!(tools.call("activity_settings_save", args, CLIENT), result);
    let changed = json!({"operationId":operation,"retentionDays":30});
    assert_eq!(tools.call("activity_settings_save", changed, CLIENT)["error"]["code"], "operation_conflict");
    assert_eq!(backend.writes.load(Ordering::SeqCst), 1);
    assert_eq!(tools.call("activity_settings_get", json!({}), CLIENT)["data"]["retentionDays"], 14);
}

#[test]
fn interrupted_approved_mutation_keeps_proposal_and_audits_uncertainty() {
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    let tools = Tools::new(manager.clone());
    let created = manager.request(json!({"command":"profile_create","clientId":"local-activity-fixture",
        "name":"Uncertaintyfixture"}));
    assert_eq!(created["ok"], true, "{created}");
    let history = || tools.call("activity_list", json!({"search":"Uncertaintyfixture"}), CLIENT);
    assert!(history()["data"]["total"].as_u64().unwrap() > 0);
    let native = native_client(CLIENT);
    manager.mcp_authorize_client(&native, true);
    let authorization = manager.mcp_approval_authorization(&native).unwrap();
    let operation = uuid::Uuid::new_v4().to_string();
    let args = json!({"operationId":operation});
    let prepare = || tools.prepare_approval(&manager, &authorization, ApprovalAction::ActivityClear, &args, CLIENT).unwrap();
    let (pending, prompt) = prepare();
    let proposal = prompt.unwrap().proposal;
    assert_eq!(pending["data"]["proposalId"], proposal);
    tools.decide_and_execute_approval(CLIENT, &operation, &proposal, true, |approved| {
        let cleared = manager.mcp_approved_activity_clear(approved.revision, authorization.clone().valid_until(approved.expires));
        assert!(cleared["state"]["activityDeleted"].as_u64().unwrap() > 0, "{cleared}");
        panic!("private native detail");
    });
    let identity = json!({"operationId":operation});
    let status = tools.call("operation_status", identity.clone(), CLIENT);
    assert_eq!(status["data"]["state"], "uncertain", "{status}");
    assert_eq!(status["data"]["proposalId"], proposal);
    assert_eq!(status["data"]["result"]["error"]["code"], "outcome_uncertain");
    assert_eq!(status["data"]["result"]["operationId"], operation);
    assert_eq!(tools.call("operation_cancel", identity, CLIENT), status);
    let (replayed, prompt) = prepare();
    assert!(prompt.is_none());
    assert_eq!(replayed, status["data"]["result"]);
    let mut executed_again = false;
    tools.decide_and_execute_approval(CLIENT, &operation, &proposal, true, |_| {
        executed_again = true;
        Value::Null
    });
    assert!(!executed_again);
    assert_eq!(history()["data"]["total"], 0);
    let audit = manager.test_activity_events(&["mcp_approval_uncertain", "mcp_approval_completed"]);
    let events = audit.as_array().unwrap();
    assert_eq!(events.len(), 1, "{audit}");
    assert_eq!(events[0]["eventType"], "mcp_approval_uncertain");
    let detail = events[0]["detail"].as_str().unwrap();
    assert!(detail.contains(&operation) && detail.contains(&proposal));
    assert!(!audit.to_string().contains("private native detail"));
}
