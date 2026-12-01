use super::*;
use crate::gateways::GatewayManager;

#[test]
fn assistant_input_limits_are_checked_in_bytes() {
    let message = || HistoryTurn {
        prompt: "ä".repeat(MAX_HISTORY_ITEM_BYTES / 2),
        text: "b".repeat(MAX_HISTORY_ITEM_BYTES),
    };
    assert!(validate_prompt("").is_err());
    assert!(validate_prompt(&"à".repeat(4097)).is_err());
    assert!(validate_prompt(&message().prompt).is_ok());
    assert!(validate_history(&[message()]).is_ok());
    assert!(validate_history(&[HistoryTurn {
        prompt: " ".into(),
        text: "reply".into(),
    }])
    .is_err());
    let too_many = (0..=MAX_HISTORY_TURNS)
        .map(|_| message())
        .collect::<Vec<_>>();
    assert!(validate_history(&too_many)
        .unwrap_err()
        .contains("12 prior turns"));
    let too_large = (0..5).map(|_| message()).collect::<Vec<_>>();
    assert!(validate_history(&too_large)
        .unwrap_err()
        .contains("65,536 bytes"));
}

#[tokio::test]
async fn unavailable_or_changed_adapter_retires_the_assistant_turn() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server
        .begin_assistant_generation(request, 0, RunProvider::ManagedAcp)
        .unwrap();
    // Revision zero cannot identify an installed adapter, so this never launches one.
    let result = server
        .finish_assistant(
            run.clone(),
            request,
            NativeProvider::Codex,
            0,
            "Check status",
            &[],
            None,
            TurnOptions::default(),
        )
        .await;
    let error = result.err().unwrap();
    assert!(
        error.starts_with("Install the official @agentclientprotocol/codex-acp adapter")
            || error == "The installed ACP adapter changed. Refresh assistant settings first.",
        "{error}"
    );
    assert!(server.check_provider_run(&run).is_err());
    assert!(server.assistant_turn.lock().unwrap().is_none());
    server.shutdown();
}

#[test]
fn operation_state_distinguishes_pending_uncertain_and_failed_results() {
    for (response, expected) in [
        (
            json!({"ok":true,"data":{"state":"awaiting-approval"}}),
            "awaiting-approval",
        ),
        (
            json!({"ok":false,"error":{"code":"outcome_pending"}}),
            "pending",
        ),
        (
            json!({"ok":false,"error":{"code":"outcome_uncertain"}}),
            "uncertain",
        ),
        (
            json!({"ok":false,"error":{"code":"invalid_arguments"}}),
            "failed",
        ),
    ] {
        assert_eq!(operation_state(&response), expected);
    }
}
