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
    let request = Uuid::new_v4();
    let run = server
        .begin_assistant_generation(request, 0, RunProvider::Embedded)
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
        .begin_desktop_assistant(Uuid::new_v4(), 0, 0, None)
        .is_err());
    assert!(server
        .begin_desktop_assistant(Uuid::new_v4(), 1, 0, None)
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
    for (revision, provider) in Provider::ACP.into_iter().enumerate() {
        let revision = revision as u64;
        let selected = server
            .select_desktop_assistant(revision, provider, || Ok(()))
            .unwrap();
        assert_eq!(selected.provider, provider);
        assert_eq!(selected.selection_revision, revision + 1);
        let error = server
            .begin_desktop_assistant_with(Uuid::new_v4(), selected.selection_revision, 0, None, |acp| {
                assert_eq!(Some(acp), provider.acp());
                None
            })
            .err()
            .unwrap();
        assert_eq!(
            error,
            "Install and sign in to the selected ACP adapter first."
        );
        assert!(server.assistant_turn.lock().unwrap().is_none());
    }
    server.shutdown();
}

#[test]
fn saved_connection_requires_an_explicit_provider_choice() {
    let available = Available {
        connections: vec![(Provider::AcpClaude, (8, "Claude ACP".into()))],
    };
    let default = available.snapshot(0, None, 0, ModelSettings::default());
    assert_eq!(
        (default.provider, default.connection_revision),
        (Provider::Off, 0)
    );
    assert!(!default.ready);
    assert!(default.model.is_empty());
    assert!(available
        .snapshot(5, Some(Provider::AcpClaude), 0, ModelSettings::default())
        .ready_for(5, 8));
    assert!(!available.snapshot(6, Some(Provider::AcpCodex), 0, ModelSettings::default()).ready);
}

#[test]
fn all_installed_acp_provider_ids_roundtrip_and_admit_only_the_selected_agent() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    for (revision, (provider, id, native)) in [
        (Provider::AcpClaude, "acpClaude", NativeProvider::Claude),
        (Provider::AcpCodex, "acpCodex", NativeProvider::Codex),
        (Provider::AcpGemini, "acpGemini", NativeProvider::Gemini),
        (
            Provider::AcpOpenCode,
            "acpOpenCode",
            NativeProvider::OpenCode,
        ),
        (Provider::AcpPi, "acpPi", NativeProvider::Pi),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(serde_json::to_value(provider).unwrap(), id);
        assert_eq!(
            serde_json::from_value::<Provider>(json!(id)).unwrap(),
            provider
        );
        let selected = server
            .select_desktop_assistant(revision as u64, provider, || Ok(()))
            .unwrap();
        let (run, admitted, _) = server
            .begin_desktop_assistant_with(
                Uuid::new_v4(),
                selected.selection_revision,
                42,
                None,
                |requested| {
                    assert_eq!(requested, native);
                    Some((42, id.to_owned()))
                },
            )
            .unwrap();
        assert_eq!(admitted, native);
        assert!(server.check_provider_run(&run).is_ok());
    }
    server.shutdown();
}

#[test]
fn acp_admission_pins_the_selected_agent_and_exact_installation_revision() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let selected = server
        .select_desktop_assistant(0, Provider::AcpCodex, || Ok(()))
        .unwrap();
    let connection = |provider| {
        assert_eq!(provider, NativeProvider::Codex);
        Some((42, "Codex ACP".to_owned()))
    };
    assert!(server
        .begin_desktop_assistant_with(Uuid::new_v4(), 0, 42, None, connection)
        .is_err());
    assert!(server
        .begin_desktop_assistant_with(Uuid::new_v4(), selected.selection_revision, 41, None, connection)
        .is_err());
    let id = Uuid::new_v4();
    let (run, provider, _) = server
        .begin_desktop_assistant_with(id, selected.selection_revision, 42, None, connection)
        .unwrap();
    assert_eq!(provider, NativeProvider::Codex);
    assert!(server.check_provider_run(&run).is_ok());
    server.retire_desktop_provider(Some(RunProvider::Embedded));
    assert!(server.check_provider_run(&run).is_ok());
    server
        .select_desktop_assistant(selected.selection_revision, Provider::AcpClaude, || Ok(()))
        .unwrap();
    assert!(server.check_provider_run(&run).is_err());
    server.shutdown();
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
