use super::{log, Bridge};
use serde_json::{json, Value};
use std::{
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

pub(super) fn review_access(bridge: &mut Bridge, log_path: &PathBuf, operation_id: &str) {
    let settings = bridge.call(30, "mcp_settings_get", json!({}));
    let arguments = json!({
        "operationId":operation_id, "scope":"write", "name":"Synthetic ACP writer",
        "expectedSettingsRevision":settings["data"]["settingsRevision"],
    });
    let request = bridge.call_result(31, "mcp_credential_create", arguments.clone());
    assert_eq!(request["data"]["state"], "awaiting-approval");
    assert!(request["data"].get("token").is_none());
    log(log_path, json!({
        "event":"accessPending", "operationId":operation_id,
        "proposalId":request["data"]["proposalId"]
    }));
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        assert!(Instant::now() < deadline, "Missing desktop access decision");
        thread::sleep(Duration::from_millis(150));
        let receipt = bridge.call(32, "operation_status", json!({"operationId":operation_id}));
        assert_eq!(receipt["data"]["proposalId"], request["data"]["proposalId"]);
        if receipt["data"]["state"] == "rejected" {
            break;
        }
        assert_eq!(receipt["data"]["state"], "awaiting-approval");
    }
    let replay = bridge.call_result(33, "mcp_credential_create", arguments);
    assert_eq!(replay["ok"], false);
    assert!(replay["data"].get("token").is_none());
    log(log_path, json!({"event":"accessRejected","operationId":operation_id}));
}

pub(super) fn run(bridge: &mut Bridge, log_path: &PathBuf, marker: &str) {
    let fields: Vec<_> = marker.split(':').collect();
    assert_eq!(fields.len(), 3, "Malformed synthetic delete marker");
    let (profile_id, revision_text, operation_id) = (fields[0], fields[1], fields[2]);
    let expected_revision = revision_text
        .parse::<u64>()
        .expect("Synthetic delete revision must be an unsigned integer");
    let arguments = json!({
        "operationId": operation_id,
        "id": profile_id,
        "expectedRevision": expected_revision
    });
    let requested = bridge.call_result(20, "profile_delete", arguments.clone());
    assert_eq!(requested["data"]["state"], "awaiting-approval", "{requested}");
    let proposal_id = requested["data"]["proposalId"].clone();
    log(log_path, json!({
        "event":"destructiveApprovalPending",
        "operationId":operation_id,
        "profileId":profile_id,
        "proposalId":proposal_id
    }));

    let deadline = Instant::now() + Duration::from_secs(45);
    let state = loop {
        assert!(Instant::now() < deadline, "Timed out awaiting destructive approval decision");
        thread::sleep(Duration::from_millis(250));
        let receipt = bridge.call(21, "operation_status", json!({"operationId":operation_id}));
        let state = receipt["data"]["state"].as_str().expect("operation state");
        if matches!(state, "completed" | "rejected") {
            break state.to_owned();
        }
        assert!(matches!(state, "awaiting-approval" | "executing"), "Unexpected operation state: {receipt}");
    };

    let receipt = bridge.call(22, "operation_status", json!({"operationId":operation_id}));
    assert_eq!(receipt["data"]["state"], state);
    let profile = bridge.call(24, "profile_get", json!({"id":profile_id}));
    if state == "completed" {
        assert_eq!(profile["ok"], false, "Approved deletion must remove the profile: {profile}");
    } else {
        assert_eq!(profile["ok"], true, "Rejected deletion must preserve the profile: {profile}");
    }
    let replay: Value = bridge.call_result(23, "profile_delete", arguments);
    log(log_path, json!({
        "event":"destructiveApprovalResolved",
        "operationId":operation_id,
        "profileId":profile_id,
        "state":state,
        "replay":replay
    }));
}
