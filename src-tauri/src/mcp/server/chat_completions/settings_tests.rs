use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "settings_removal_tests.rs"]
mod removal;

const FIXTURE_KEY: &str = "fixture-provider-key-never-plaintext-in-sqlite";
static TEST_CONTROL: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[derive(Default)]
struct FixtureSealer {
    locked: AtomicBool,
}

impl NativeSealer for FixtureSealer {
    fn available(&self) -> Result<(), String> {
        if self.locked.load(Ordering::SeqCst) {
            Err("fixture native protection locked".into())
        } else {
            Ok(())
        }
    }
    fn seal(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        self.available()?;
        Ok(b"sealed:"
            .iter()
            .copied()
            .chain(bytes.iter().map(|byte| byte ^ 0xa5))
            .collect())
    }
    fn unseal(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        self.available()?;
        let bytes = bytes
            .strip_prefix(b"sealed:")
            .ok_or("damaged fixture secret")?;
        Ok(bytes.iter().map(|byte| byte ^ 0xa5).collect())
    }
}

fn record() -> Protected {
    Protected {
        endpoint: "https://example.test/v1".into(),
        model: "fixture-model".into(),
        api_key: FIXTURE_KEY.into(),
    }
}

fn store(path: &Path, sealer: Arc<dyn NativeSealer>) -> Store {
    Store {
        database: Database::for_namespace(path),
        sealer,
    }
}

#[test]
fn provider_record_is_sealed_and_only_safe_metadata_survives_reopen() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let sealer = Arc::new(FixtureSealer::default());
    let saved = store(&path, sealer.clone()).save(0, &record()).unwrap();
    assert_eq!(saved.revision, 1);
    assert_eq!(store(&path, sealer.clone()).read().unwrap(), saved);
    let metadata = serde_json::to_string(&saved).unwrap();
    assert!(!metadata.contains(FIXTURE_KEY));
    assert!(!metadata.contains("apiKey"));
    assert!(!metadata.contains("unavailable"));
    let database = Database::for_namespace(&path).unwrap();
    let payload = database.read(DOMAIN, KEY).unwrap().unwrap().payload;
    assert!(payload.starts_with(b"sealed:"));
    assert!(!payload
        .windows(FIXTURE_KEY.len())
        .any(|part| part == FIXTURE_KEY.as_bytes()));
    let (_, restored) = store(&path, sealer).load().unwrap();
    let restored = restored.unwrap();
    assert_eq!(restored.api_key, FIXTURE_KEY);
    assert_eq!(restored.endpoint, "https://example.test/v1");
}

#[test]
fn stale_replacement_or_removal_cannot_change_the_newer_provider() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let sealer = Arc::new(FixtureSealer::default());
    let first = store(&path, sealer.clone());
    let stale = store(&path, sealer.clone());
    first.save(0, &record()).unwrap();
    let mut next = record();
    next.endpoint = "https://other.example.test/v1".into();
    next.api_key = "a-new-key-for-the-new-destination".into();
    let saved = first.save(1, &next).unwrap();
    assert!(stale.save(1, &record()).is_err());
    assert!(stale.remove(1).is_err());
    assert_eq!(first.read().unwrap(), saved);
    let removed = first.remove(2).unwrap();
    assert_eq!(
        removed,
        Snapshot {
            revision: 3,
            provider: None,
            unavailable: false,
        }
    );
    assert!(stale.save(0, &record()).is_err());
    assert_eq!(store(&path, sealer).read().unwrap(), removed);
}

#[test]
fn a_missing_key_or_locked_protector_never_overwrites_saved_authority() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let sealer = Arc::new(FixtureSealer::default());
    let saved = store(&path, sealer.clone());
    saved.save(0, &record()).unwrap();
    let before = saved
        .database()
        .unwrap()
        .read(DOMAIN, KEY)
        .unwrap()
        .unwrap();
    let mut changed = record();
    changed.endpoint = "https://replacement.example.test/v1".into();
    changed.api_key.clear();
    assert!(saved.save(1, &changed).is_err());
    sealer.locked.store(true, Ordering::SeqCst);
    let recovery = saved.read().unwrap();
    assert_eq!(recovery.revision, 1);
    assert!(recovery.unavailable);
    assert_eq!(recovery.provider, None);
    assert_eq!(
        serde_json::to_value(recovery).unwrap(),
        serde_json::json!({"revision":1,"provider":null,"unavailable":true})
    );
    assert_eq!(saved.save(1, &record()).unwrap_err(), UNAVAILABLE);
    assert_eq!(
        saved
            .database()
            .unwrap()
            .read(DOMAIN, KEY)
            .unwrap()
            .unwrap(),
        before
    );
    let removed = saved.remove(1).unwrap();
    assert_eq!(removed.provider, None);
}

#[test]
fn damaged_records_are_preserved_until_explicit_removal() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let saved = store(&path, Arc::new(FixtureSealer::default()));
    saved
        .database()
        .unwrap()
        .commit(&[Change {
            domain: DOMAIN,
            key: KEY,
            expected_revision: 0,
            payload: Some(b"damaged"),
        }])
        .unwrap();
    let recovery = saved.read().unwrap();
    assert_eq!(recovery.revision, 1);
    assert!(recovery.unavailable);
    assert_eq!(recovery.provider, None);
    assert!(saved.save(1, &record()).is_err());
    assert_eq!(
        saved
            .database()
            .unwrap()
            .read(DOMAIN, KEY)
            .unwrap()
            .unwrap()
            .payload,
        b"damaged"
    );
    assert!(saved.remove(0).is_err());
    assert_eq!(saved.remove(1).unwrap().provider, None);
}

#[cfg(windows)]
#[test]
fn actual_native_protection_keeps_key_bytes_out_of_sqlite() {
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let store = Store::open(Some(&path));
    store.save(0, &record()).unwrap();
    assert_eq!(Store::open(Some(&path)).read().unwrap().revision, 1);
    let bytes = std::fs::read(store.database().unwrap().path()).unwrap();
    assert!(!bytes
        .windows(FIXTURE_KEY.len())
        .any(|part| part == FIXTURE_KEY.as_bytes()));
}

fn provider_fixture(calls: usize, key: &'static str) -> (String, std::thread::JoinHandle<()>) {
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        for _ in 0..calls {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .unwrap();
            let mut reader = BufReader::new(&mut socket);
            let mut length = 0;
            let mut authorization = false;
            loop {
                let mut line = String::new();
                assert!(reader.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = value.trim().parse::<usize>().unwrap();
                    } else if name.eq_ignore_ascii_case("authorization") {
                        assert_eq!(value.trim(), format!("Bearer {key}"));
                        authorization = true;
                    }
                }
            }
            let mut body = vec![0; length];
            reader.read_exact(&mut body).unwrap();
            assert!(authorization);
            assert!(!String::from_utf8_lossy(&body).contains(key));
            let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                body["tools"][0]["function"]["name"],
                "cockpit_connection_check"
            );
            let payload = concat!(
                "data: {\"choices\":[{\"index\":0,\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"probe\",\"type\":\"function\",\"function\":{\"name\":\"cockpit_connection_check\",\"arguments\":\"{}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}", payload.len()).unwrap();
        }
    });
    (endpoint, worker)
}

#[test]
fn saved_provider_commands_validate_probe_authorization_and_revision() {
    let _test_control = TEST_CONTROL.lock().unwrap();
    use crate::{
        gateways::GatewayManager,
        mcp::{assistant_selection::Provider, RunProvider},
    };
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(path.clone()),
    );
    *server.chat_completions_settings.lock().unwrap() =
        store(&path, Arc::new(FixtureSealer::default()));
    let (endpoint, fixture) = provider_fixture(3, FIXTURE_KEY);
    let update = |revision, key: &str| Update {
        expected_revision: revision,
        endpoint: endpoint.clone(),
        model: "fixture-model".into(),
        api_key: key.into(),
    };
    assert_eq!(
        server.chat_completions_settings().unwrap(),
        Snapshot::default()
    );
    let active = server
        .start_assistant_run(RunProvider::Embedded, 0)
        .unwrap();
    assert!(server
        .save_chat_completions_settings(update(0, ""), || Ok(()))
        .is_err());
    let saved = server
        .save_chat_completions_settings(update(0, FIXTURE_KEY), || Ok(()))
        .unwrap();
    assert_eq!(saved.revision, 1);
    assert!(server.check_provider_run(&active).is_ok());
    assert!(server
        .save_chat_completions_settings(update(0, FIXTURE_KEY), || Ok(()))
        .is_err());
    assert!(server.probe_saved_chat_completions(0, || Ok(())).is_err());
    assert!(server
        .probe_saved_chat_completions(1, || Err::<(), _>("revoked".into()))
        .is_err());
    let client = "saved-provider-settings-test";
    let metadata = server.tools.call(
        "assistant_api_connection_get",
        serde_json::json!({}),
        client,
    );
    assert_eq!(metadata["data"], serde_json::to_value(&saved).unwrap());
    let request = || serde_json::json!({"expectedRevision":1,"operationId":uuid::Uuid::new_v4()});
    let unauthorized = server
        .tools
        .call("assistant_api_connection_probe", request(), client);
    assert_eq!(unauthorized["ok"], false);
    assert_eq!(
        server.tools.call_with_authority(
            "assistant_api_connection_probe",
            request(),
            client,
            || Ok(())
        )["data"]["model"],
        "fixture-model"
    );
    assert!(server
        .save_chat_completions_settings(update(1, FIXTURE_KEY), || Err::<(), _>("revoked".into()))
        .is_err());
    assert_eq!(server.chat_completions_settings().unwrap(), saved);
    assert!(server
        .remove_chat_completions_settings(0, || Ok(()))
        .is_err());
    assert!(server
        .remove_chat_completions_settings(1, || Err::<(), _>("revoked".into()))
        .is_err());
    server
        .select_desktop_assistant(0, Provider::ChatCompletions, || Ok(()))
        .unwrap();
    assert!(server
        .begin_desktop_assistant(uuid::Uuid::new_v4(), 0, 1)
        .is_err());
    assert!(server
        .begin_desktop_assistant(uuid::Uuid::new_v4(), 1, 0)
        .is_err());
    let (api_run, _, model) = server
        .begin_desktop_assistant(uuid::Uuid::new_v4(), 1, 1)
        .unwrap();
    assert_eq!(model, "fixture-model");
    assert!(api_run.provider() == RunProvider::ApiKey);
    assert!(server.check_provider_run(&api_run).is_ok());
    let removed = server
        .remove_chat_completions_settings(1, || Ok(()))
        .unwrap();
    assert_eq!(
        removed,
        Snapshot {
            revision: 2,
            provider: None,
            unavailable: false,
        }
    );
    assert!(server.probe_saved_chat_completions(2, || Ok(())).is_err());
    assert!(server.check_provider_run(&api_run).is_err());
    assert!(server
        .begin_desktop_assistant(uuid::Uuid::new_v4(), 1, 1)
        .is_err());
    fixture.join().unwrap();
    server.shutdown();
}

#[test]
fn active_probe_fences_removal_and_other_saved_probe_admission() {
    let _test_control = TEST_CONTROL.lock().unwrap();
    use crate::gateways::GatewayManager;
    let root = crate::test_directory();
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(root.path().join("mcp-v1.json")),
    );
    let _permit = super::super::PROBE_SLOT.try_acquire().unwrap();
    assert_eq!(
        server
            .remove_chat_completions_settings(0, || Ok(()))
            .unwrap_err(),
        "An API connection test is already running."
    );
    assert_eq!(
        server
            .probe_saved_chat_completions(0, || Ok(()))
            .err()
            .unwrap(),
        "An API connection test is already running."
    );
    server.shutdown();
}

#[test]
fn unreadable_provider_can_be_forgotten_without_sending_a_replacement_key() {
    use crate::gateways::GatewayManager;
    let _test_control = TEST_CONTROL.lock().unwrap();
    let root = crate::test_directory();
    let path = root.path().join("mcp-v1.json");
    let server = Server::open(
        Arc::new(GatewayManager::mcp_test_manager()),
        Some(path.clone()),
    );
    let sealer = Arc::new(FixtureSealer::default());
    *server.chat_completions_settings.lock().unwrap() = store(&path, sealer.clone());
    server
        .chat_completions_settings
        .lock()
        .unwrap()
        .save(0, &record())
        .unwrap();
    sealer.locked.store(true, Ordering::SeqCst);
    assert!(server.chat_completions_settings().unwrap().unavailable);
    let destination = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let update = Update {
        expected_revision: 1,
        endpoint: format!("http://{}/v1", destination.local_addr().unwrap()),
        model: "fixture-model".into(),
        api_key: "replacement-key".into(),
    };
    assert_eq!(
        server
            .save_chat_completions_settings(update, || Ok(()))
            .unwrap_err(),
        UNAVAILABLE
    );
    assert!(server.probe_saved_chat_completions(1, || Ok(())).is_err());
    destination.set_nonblocking(true).unwrap();
    assert_eq!(
        destination.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    assert_eq!(
        server
            .remove_chat_completions_settings(1, || Ok(()))
            .unwrap()
            .revision,
        2
    );
    assert_eq!(server.chat_completions_settings().unwrap().provider, None);
    server.shutdown();
}
