use super::*;
use crate::{gateways::GatewayManager, mcp::ollama::readiness::Verified};
use std::time::{Duration, Instant};

fn update(revision: u64, enabled: bool, model: &str) -> Update {
    Update {
        expected_revision: revision,
        enabled,
        port: 11434,
        model: model.into(),
    }
}

fn verify(server: &Server, model: &str, age: Duration) {
    *server.ollama_readiness.lock().unwrap() = Some(Verified {
        port: 11434,
        model: model.into(),
        verified_at: Instant::now() - age,
    });
}

#[test]
fn ollama_settings_persist_and_bind_turns_to_a_verified_revision() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let open = || {
        Server::open(
            Arc::new(GatewayManager::mcp_test_manager()),
            Some(path.clone()),
        )
    };
    let server = open();
    assert_eq!(
        server.ollama_settings().unwrap().settings,
        Connection::default()
    );
    assert!(server.begin_saved_ollama(Uuid::new_v4(), 0).is_err());
    assert!(server
        .save_ollama_settings(update(0, true, "model"), || Ok(()))
        .is_err());
    verify(&server, "other-model", Duration::ZERO);
    assert!(server
        .save_ollama_settings(update(0, true, "model"), || Ok(()))
        .is_err());
    verify(&server, "model", Duration::from_secs(601));
    assert!(server
        .save_ollama_settings(update(0, true, "model"), || Ok(()))
        .is_err());
    verify(&server, "model", Duration::ZERO);
    assert!(server
        .save_ollama_settings(update(0, true, "model"), || Err::<(), _>(
            "authorization expired".into()
        ))
        .is_err());
    assert_eq!(server.ollama_settings().unwrap().revision, 0);
    let saved = server
        .save_ollama_settings(update(0, true, "model"), || Ok(()))
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert!(saved.settings.enabled);
    assert!(server
        .save_ollama_settings(update(0, false, "model"), || Ok(()))
        .is_err());
    assert_eq!(
        server
            .save_ollama_settings(update(1, true, "model"), || Ok(()))
            .unwrap()
            .revision,
        1
    );
    server.shutdown();

    let restarted = open();
    let saved_after_restart = restarted.ollama_settings().unwrap();
    assert_eq!(saved_after_restart.revision, saved.revision);
    assert_eq!(saved_after_restart.settings, saved.settings);
    let (legacy, connection) = restarted.begin_implicit_ollama(Uuid::new_v4(), 1).unwrap();
    let (active, transport, selected_model) = restarted
        .begin_desktop_assistant(Uuid::new_v4(), 0, 1)
        .unwrap();
    assert!(matches!(
        transport,
        crate::mcp::ollama::Transport::Ollama(11434)
    ));
    assert_eq!(selected_model, connection.model);
    assert!(restarted.check_provider_run(&legacy).is_err());
    assert_eq!(active.identity().provider_generation, 1);
    assert_eq!(connection.model, "model");
    assert!(restarted.begin_saved_ollama(Uuid::new_v4(), 0).is_err());
    assert!(restarted
        .save_ollama_settings(update(1, true, "untested"), || Ok(()))
        .is_err());
    assert!(restarted.check_provider_run(&active).is_ok());
    let client = "ollama-settings-test";
    let via_mcp = restarted.tools.call(
        "assistant_ollama_settings_get",
        serde_json::json!({}),
        client,
    );
    assert_eq!(via_mcp["data"]["revision"], 1);
    let disabled_via_mcp = restarted.tools.call_with_authority(
        "assistant_ollama_settings_save",
        serde_json::json!({"operationId":Uuid::new_v4(),"expectedRevision":1,"enabled":false,"port":11434,"model":"model"}),
        client,
        || Ok(()),
    );
    assert_eq!(disabled_via_mcp["ok"], true);
    let disabled = restarted.ollama_settings().unwrap();
    assert_eq!(disabled.revision, 2);
    assert!(!disabled.settings.enabled);
    assert!(restarted.check_provider_run(&active).is_err());
    assert!(restarted.begin_saved_ollama(Uuid::new_v4(), 2).is_err());
    restarted.shutdown();
}

#[test]
fn ollama_settings_preserve_invalid_records_and_support_a_disabled_draft() {
    let mut store = Store::open(None);
    let disabled = Connection {
        enabled: false,
        port: 11434,
        model: "draft".into(),
    };
    assert_eq!(store.save(disabled.clone()).unwrap().settings, disabled);
    assert!(store
        .save(Connection {
            port: 80,
            ..disabled
        })
        .is_err());
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    crate::persistence::test_support::record(&path, "security", "assistant-ollama", b"invalid");
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(path.clone()),
    );
    assert!(server.ollama_settings().is_err());
    assert!(server
        .save_ollama_settings(update(1, false, ""), || Ok(()))
        .is_err());
    let database = Database::for_namespace(&path).unwrap();
    assert_eq!(
        database
            .read("security", "assistant-ollama")
            .unwrap()
            .unwrap()
            .payload,
        b"invalid"
    );
    server.shutdown();
}
