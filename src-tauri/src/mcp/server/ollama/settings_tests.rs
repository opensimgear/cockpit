use super::*;
use crate::{gateways::GatewayManager, mcp::{assistant_selection::Provider, ollama::readiness::Verified}};
use std::time::{Duration, Instant};

#[tokio::test]
async fn authenticated_turns_replay_and_settle_only_for_the_owner() {
    use super::super::tests::{receive, respond};
    use crate::mcp::SettingsUpdate;
    use serde_json::json;
    use std::{net::TcpListener, thread};

    let provider = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = provider.local_addr().unwrap().port();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let listener_port = listener.local_addr().unwrap().port();
    drop(listener);
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    *server.ollama_readiness.lock().unwrap() = Some(Verified {
        port,
        model: "fixture".into(),
        verified_at: Instant::now(),
    });
    server
        .save_ollama_settings(
            Update {
                expected_revision: 0,
                enabled: true,
                port,
                model: "fixture".into(),
            },
            || Ok(()),
        )
        .unwrap();
    let first = server
        .create_credential("First".into(), "write".into(), 0)
        .unwrap();
    let second = server
        .create_credential("Second".into(), "write".into(), 1)
        .unwrap();
    server
        .configure(SettingsUpdate {
            expected_settings_revision: 2,
            enabled: true,
            port: listener_port,
        })
        .unwrap();
    let generation = server.state.lock().unwrap().generation;
    let owner = server
        .authenticate(first["token"].as_str().unwrap(), generation)
        .unwrap();
    let other = server
        .authenticate(second["token"].as_str().unwrap(), generation)
        .unwrap();
    let off = server.external_turn_tool(owner.clone().into(), "assistant_turn_start",
        json!({"operationId":Uuid::new_v4(),"selectionRevision":0,"expectedRevision":1,"prompt":"Stay off"}));
    assert_eq!(off["ok"], false, "{off}");
    assert!(server.ollama.lock().unwrap().is_none());
    server.select_desktop_assistant(0, Provider::Ollama, || Ok(())).unwrap();
    let (arrived, wait_for_request) = tokio::sync::oneshot::channel();
    let (release, wait_for_finish) = std::sync::mpsc::channel();
    let (continued, wait_for_continuation) = tokio::sync::oneshot::channel();
    let (release_continuation, finish_continuation) = std::sync::mpsc::channel();
    let fixture = thread::spawn(move || {
        let (mut socket, _) = provider.accept().unwrap();
        receive(&mut socket);
        arrived.send(()).unwrap();
        wait_for_finish
            .recv_timeout(Duration::from_secs(8))
            .unwrap();
        respond(
            &mut socket,
            &[json!({"message":{"role":"assistant","content":"late"},"done":true})],
        );
        let (mut socket, _) = provider.accept().unwrap();
        let accepted = receive(&mut socket);
        assert_eq!(accepted["messages"].as_array().unwrap().len(), 2);
        respond(
            &mut socket,
            &[json!({"message":{"role":"assistant","content":"remembered"},"done":true})],
        );
        let (mut socket, _) = provider.accept().unwrap();
        let next = receive(&mut socket);
        assert_eq!(next["messages"].as_array().unwrap()[1..], [
            json!({"role":"user","content":"remember this"}),
            json!({"role":"assistant","content":"remembered"}),
            json!({"role":"user","content":"continue"}),
        ]);
        continued.send(()).unwrap();
        finish_continuation.recv_timeout(Duration::from_secs(8)).unwrap();
    });

    let id = Uuid::new_v4();
    let args =
        json!({"operationId":id,"selectionRevision":1,"expectedRevision":1,"prompt":"fixture"});
    let start =
        server.external_turn_tool(owner.clone().into(), "assistant_turn_start", args.clone());
    assert_eq!(start["data"]["state"], "running", "{start}");
    assert_eq!(start["data"]["conversationId"], id.to_string());
    tokio::time::timeout(Duration::from_secs(5), wait_for_request)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        server.external_turn_tool(owner.clone().into(), "assistant_turn_start", args.clone())["data"]
            ["state"],
        "running"
    );
    let request = json!({"requestId":id});
    assert_eq!(
        server.external_turn_tool(
            other.clone().into(),
            "assistant_turn_status",
            request.clone()
        )["ok"],
        false
    );
    assert_eq!(
        server.external_turn_tool(other.clone().into(), "assistant_turn_stop", request.clone())["ok"],
        false
    );
    assert_eq!(
        server.external_turn_tool(owner.clone().into(), "assistant_turn_stop", request.clone())
            ["data"]["state"],
        "cancelling"
    );
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let status = server.external_turn_tool(
                owner.clone().into(),
                "assistant_turn_status",
                request.clone(),
            );
            if status["data"]["state"] == "cancelled" {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    release.send(()).unwrap();

    let call = |name, args| server.external_turn_tool(owner.clone().into(), name, args);
    let conversation = json!({"conversationId":id,"selectionRevision":1,"expectedRevision":1});
    let get = "assistant_conversation_get";
    let clear = "assistant_conversation_clear";
    assert_eq!(call(get, conversation.clone())["data"]["turns"][0]["state"], "cancelled");
    assert_eq!(server.external_turn_tool(other.clone().into(), get, conversation.clone())["ok"], false);
    assert_eq!(server.external_turn_tool(other.into(), clear, conversation.clone())["ok"], false);
    let mut stale = conversation.clone();
    stale["expectedRevision"] = json!(2);
    assert_eq!(call(get, stale)["ok"], false);

    let completed = Uuid::new_v4();
    let start = |request, prompt| {
        let mut next = conversation.clone();
        next["operationId"] = json!(request);
        next["prompt"] = json!(prompt);
        call("assistant_turn_start", next)
    };
    assert_eq!(start(completed, "remember this")["ok"], true);
    let wait_for = |request: Uuid, expected: &'static str| {
        let call = &call;
        tokio::time::timeout(Duration::from_secs(5), async move {
            loop {
                let status = call("assistant_turn_status", json!({"requestId":request}));
                if status["data"]["state"] == expected {
                    return status;
                }
                tokio::task::yield_now().await;
            }
        })
    };
    assert_eq!(wait_for(completed, "completed").await.unwrap()["data"]["answer"]["text"], "remembered");
    assert_eq!(call(get, conversation.clone())["data"]["turns"][1]["text"], "remembered");
    let active = Uuid::new_v4();
    assert_eq!(start(active, "continue")["ok"], true);
    tokio::time::timeout(Duration::from_secs(5), wait_for_continuation).await.unwrap().unwrap();
    let cleared = call(clear, conversation.clone());
    assert_eq!(cleared["data"]["receiptRequestIds"], json!([id, completed, active]));
    assert_eq!(call(clear, conversation.clone()), cleared);
    assert_eq!(wait_for(active, "cancelled").await.unwrap()["data"]["conversationCleared"], true);
    release_continuation.send(()).unwrap();
    assert_eq!(call(get, conversation.clone())["ok"], false);
    assert_eq!(call("assistant_turn_start", args)["ok"], false);
    assert_eq!(start(Uuid::new_v4(), "new request on cleared history")["ok"], false);
    let redacted = call("assistant_turn_status", json!({"requestId":completed}));
    assert_eq!(redacted["data"]["conversationCleared"], true);
    assert!(redacted["data"]["answer"].get("text").is_none());
    fixture.join().unwrap();
    server.shutdown();
}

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
    assert!(server.begin_desktop_assistant(Uuid::new_v4(), 0, 0).is_err());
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
    assert!(matches!(
        restarted.begin_desktop_assistant(Uuid::new_v4(), 0, 1),
        Err(error) if error == "Enable the assistant first."
    ));
    assert!(restarted.ollama.lock().unwrap().is_none());
    restarted.select_desktop_assistant(0, Provider::Ollama, || Ok(())).unwrap();
    let (active, transport, selected_model) = restarted
        .begin_desktop_assistant(Uuid::new_v4(), 1, 1)
        .unwrap();
    assert!(matches!(
        transport,
        crate::mcp::ollama::Transport::Ollama(11434)
    ));
    assert_eq!(selected_model, "model");
    assert_eq!(active.identity().provider_generation, 1);
    assert!(restarted.begin_desktop_assistant(Uuid::new_v4(), 1, 0).is_err());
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
    assert!(restarted.begin_desktop_assistant(Uuid::new_v4(), 1, 2).is_err());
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
