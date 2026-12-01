use super::*;
use crate::gateways::GatewayManager;
use serde_json::json;

#[test]
fn explicit_off_is_persisted_and_retires_the_exact_desktop_request() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(path.clone()),
    );
    let initial = server.desktop_assistant_settings().unwrap();
    assert_eq!(initial.provider, Provider::Off);
    assert_eq!(initial.selection_revision, 0);
    assert!(!initial.ready);
    assert!(!initial.ollama_available);
    assert!(!initial.api_available);
    let request = Uuid::new_v4();
    let run = server
        .begin_ollama_generation(request, 0, RunProvider::Embedded)
        .unwrap();
    assert!(server.check_provider_run(&run).is_ok());
    assert!(server
        .select_desktop_assistant(0, Provider::Off, || Err::<(), _>("revoked".into()))
        .is_err());
    assert!(server.check_provider_run(&run).is_ok());
    let disabled = server
        .select_desktop_assistant(0, Provider::Off, || Ok(()))
        .unwrap();
    assert_eq!(disabled.selection_revision, 1);
    assert!(server.check_provider_run(&run).is_err());
    assert!(server
        .select_desktop_assistant(0, Provider::Off, || Ok(()))
        .is_err());
    assert_eq!(
        server
            .select_desktop_assistant(1, Provider::Off, || Ok(()))
            .unwrap()
            .selection_revision,
        1,
    );
    assert!(server
        .begin_desktop_assistant(Uuid::new_v4(), 0, 0)
        .is_err());
    assert!(server
        .begin_desktop_assistant(Uuid::new_v4(), 1, 0)
        .is_err());
    server.shutdown();

    let reopened = Server::open(Arc::new(GatewayManager::mcp_test_manager()), Some(path));
    let restored = reopened.desktop_assistant_settings().unwrap();
    assert_eq!(
        (restored.selection_revision, restored.provider),
        (1, Provider::Off)
    );
    reopened.shutdown();
}

#[test]
fn unconfigured_selection_requires_setup_before_any_turn_can_start() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    for (revision, provider) in [Provider::ChatCompletions, Provider::Ollama]
        .into_iter()
        .enumerate()
    {
        let revision = revision as u64;
        let selected = server
            .select_desktop_assistant(revision, provider, || Ok(()))
            .unwrap();
        assert_eq!(selected.provider, provider);
        assert_eq!(selected.selection_revision, revision + 1);
        assert!(!selected.ready);
        assert_eq!(selected.connection_revision, 0);
        assert!(server
            .begin_desktop_assistant(Uuid::new_v4(), selected.selection_revision, 0)
            .is_err());
        assert!(server.ollama.lock().unwrap().is_none());
    }
    server.shutdown();
}

#[test]
fn saved_connection_requires_an_explicit_provider_choice() {
    let available = Available {
        ollama: Some((3, "local".into())),
        api: None,
    };
    let default = available.snapshot(0, None);
    assert_eq!(
        (default.provider, default.connection_revision),
        (Provider::Off, 0)
    );
    assert!(!default.ready);
    assert!(default.ollama_available);
    assert!(default.model.is_empty());
    let ollama = available.snapshot(1, Some(Provider::Ollama));
    assert_eq!((ollama.provider, ollama.connection_revision), (Provider::Ollama, 3));
    assert!(ollama.ready);
    assert_eq!(ollama.model, "local");
    let selected = available.snapshot(4, Some(Provider::ChatCompletions));
    assert_eq!(selected.provider, Provider::ChatCompletions);
    assert_eq!(selected.connection_revision, 0);
    assert!(selected.ollama_available);
    assert!(!selected.ready);
}

#[test]
fn provider_selection_mcp_requires_authority_and_reports_safe_revision() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let client = "provider-selection-test";
    let initial = server
        .tools
        .call("assistant_provider_get", json!({}), client);
    assert_eq!(initial["data"]["selectionRevision"], 0);
    let request = || {
        json!({
            "operationId": Uuid::new_v4(),
            "expectedRevision": 0,
            "provider": "off",
        })
    };
    let denied = server
        .tools
        .call("assistant_provider_select", request(), client);
    assert_eq!(denied["ok"], false);
    let saved =
        server
            .tools
            .call_with_authority("assistant_provider_select", request(), client, || Ok(()));
    assert_eq!(saved["data"]["selectionRevision"], 1);
    assert_eq!(saved["data"]["provider"], "off");
    let stale =
        server
            .tools
            .call_with_authority("assistant_provider_select", request(), client, || Ok(()));
    assert_eq!(stale["ok"], false);
    server.shutdown();
}
