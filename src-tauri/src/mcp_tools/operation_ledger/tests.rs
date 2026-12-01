use super::*;
use std::time::Duration;

fn assistant() -> String {
    format!("{}{}", super::super::ASSISTANT_RUN_PREFIX, uuid::Uuid::new_v4())
}

#[test]
fn assistant_admission_is_independent_and_late_durable_publication_is_denied() {
    let mut ledger = Ledger::default();
    for expect in 0..MAX_CLIENTS {
        assert!(matches!(ledger.begin(&format!("external-{expect}"), "write", "args".into()), Ok(Admission::Fresh)));
    }

    let client = assistant();
    let operation = uuid::Uuid::new_v4();
    let id = operation.to_string();
    ledger.start_assistant_run(&client);
    assert!(matches!(ledger.begin(&client, &id, "args".into()), Ok(Admission::Fresh)));
    ledger.retire_assistant_run(&client, true);

    let delayed = ledger.publish_approval(&client, &id, proposal(Instant::now() + Duration::from_secs(5)));
    assert_eq!(delayed.unwrap_err()["error"]["code"], "access_denied");
    assert_eq!(ledger.assistant_receipt(&client, operation).unwrap().phase, Cancelled);
    assert_eq!(ledger.status(&client, &id)["error"]["code"], "operation_unknown");
    assert!(ledger.begin(&client, "another", "args".into()).is_err());
}

#[test]
fn retired_receipts_update_without_payloads_and_evicted_runs_cannot_return() {
    let mut ledger = Ledger::default();
    let first = assistant();
    let operation = uuid::Uuid::new_v4();
    let id = operation.to_string();
    ledger.start_assistant_run(&first);
    assert!(matches!(ledger.begin(&first, &id, "args".into()), Ok(Admission::Fresh)));
    ledger.retire_assistant_run(&first, false);
    assert_eq!(ledger.assistant_receipt(&first, operation).unwrap().phase, Pending);

    let result = json!({"ok":true,"data":{"nonReceiptValue":"native fixture"}});
    ledger.finish(&first, &id, "profiles_list", &result);
    let receipt = ledger.assistant_receipt(&first, operation).unwrap();
    assert_eq!(serde_json::to_value(receipt).unwrap(), json!({
        "operationId": operation, "proposalId": null, "phase": "completed"
    }));
    let (entry, active) = ledger.completion_entry(&first, &id).unwrap();
    assert!(!active);
    assert!(matches!(entry.state, State::Terminal(Completed, Value::Null)));

    for _ in 0..32 {
        let next = assistant();
        ledger.start_assistant_run(&next);
        assert!(matches!(ledger.begin(&next, &id, "args".into()), Ok(Admission::Fresh)));
        ledger.retire_assistant_run(&next, false);
    }
    ledger.finish(&first, &id, "profiles_list", &result);
    assert!(ledger.assistant_receipt(&first, operation).is_none());
    assert!(ledger.begin(&first, &id, "args".into()).is_err());
}

#[test]
fn retired_profile_receipts_retain_only_the_verified_destination() {
    let mut ledger = Ledger::default();
    let profile = uuid::Uuid::new_v4();
    let writes = [
        ("profile_create", json!({"ok":true,"data":{"document":{"id":profile,"name":"Saved"}}}), Some(profile)),
        ("profile_delete", json!({"ok":true,"data":{"document":{"id":profile}}}), None),
        ("profile_rename", json!({"ok":false,"data":{"document":{"id":profile}}}), None),
        ("profile_import", json!({"ok":true,"data":{"document":{"id":"foreign://example"}}}), None),
    ];
    for (tool, result, profile_id) in writes {
        let client = assistant();
        ledger.start_assistant_run(&client);
        let operation = uuid::Uuid::new_v4();
        let id = operation.to_string();
        assert!(matches!(ledger.begin(&client, &id, tool.into()), Ok(Admission::Fresh)));
        ledger.finish(&client, &id, tool, &result);
        assert_eq!(ledger.assistant_receipt(&client, operation).unwrap().profile_id, profile_id);
        ledger.retire_assistant_run(&client, true);
        assert_eq!(ledger.assistant_receipt(&client, operation).unwrap().profile_id, profile_id);
        let (entry, active) = ledger.completion_entry(&client, &id).unwrap();
        assert!(!active && matches!(entry.state, State::Terminal(_, Value::Null)));
    }
}

fn proposal(deadline: Instant) -> Proposal {
    Proposal {
        id: "proposal".into(),
        target: "saved".into(),
        revision: 7,
        evidence: TargetEvidence::Profile { owner: Value::Null },
        expires: deadline,
    }
}

#[test]
fn proposal_expires_and_retains_identity_without_re_admission() {
    let mut ledger = Ledger::default();
    let expired = proposal(Instant::now());
    ledger
        .submit("client", "operation", "args".into(), expired.clone())
        .unwrap();
    assert_eq!(
        ledger.status("client", "operation")["data"]["state"],
        "expired"
    );
    assert!(ledger
        .decide("client", "operation", &expired.id, true)
        .is_none());
    let replay = ledger
        .submit("client", "operation", "args".into(), expired)
        .unwrap();
    assert!(!replay.1);
    assert_eq!(replay.0["error"]["code"], "approval_expired");
    assert_eq!(
        ledger.status("client", "operation")["data"]["proposalId"],
        "proposal"
    );
}

#[test]
fn wrong_client_cannot_decide_and_native_consumption_is_one_use() {
    let mut ledger = Ledger::default();
    let pending = proposal(Instant::now() + Duration::from_secs(60));
    ledger
        .submit("client", "operation", "args".into(), pending)
        .unwrap();
    assert_eq!(
        ledger.cancel("other", "operation")["error"]["code"],
        "operation_unknown"
    );
    assert!(ledger
        .decide("other", "operation", "proposal", true)
        .is_none());
    assert!(ledger
        .decide("client", "operation", "proposal", true)
        .is_some());
    assert_eq!(
        ledger.cancel("client", "operation")["data"]["state"],
        "executing"
    );
    assert!(ledger
        .decide("client", "operation", "proposal", true)
        .is_none());
    ledger.finish_approval(
        "client",
        "operation",
        &failure("revision_conflict", "Target changed.", false),
    );
    assert_eq!(
        ledger.status("client", "operation")["data"]["state"],
        "stale"
    );
}

#[test]
fn approval_without_a_success_receipt_finishes_as_failed() {
    let mut ledger = Ledger::default();
    let pending = proposal(Instant::now() + Duration::from_secs(60));
    ledger
        .submit("client", "operation", "args".into(), pending)
        .unwrap();
    assert!(ledger.decide("client", "operation", "proposal", true).is_some());
    let failed = failure("native_rejected", "Native work returned an error.", false);
    ledger.finish_approval("client", "operation", &failed);
    let status = ledger.status("client", "operation");
    assert_eq!(status["data"]["state"], "failed");
    assert_eq!(status["data"]["result"], failed);
    assert_eq!(status["data"]["proposalId"], "proposal");
}
