//! Explicit loopback proof. The paired browser runs the built app and the real
//! Hub owns the session. Only the simulator samples and the input sink are fixtures.
use osg_companion_service::{
    browser::BrowserAsset,
    server::{ServerConfig, ServerRuntime},
    FeedbackBinding, FeedbackMode, FeedbackProvenance, FeedbackSample, FeedbackSource,
    FeedbackStatus, FeedbackValue, Hub, InputValue, SourceChange, SourceDefinition, SourceSink,
    SourceToken,
};
use serde_json::{json, Value};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const PANEL: &str = "browser-fixture";
const CHANNEL: &str = "toggle_out_confirmation";

#[derive(Default)]
struct Inputs(Mutex<Vec<bool>>);

impl SourceSink for Inputs {
    fn register(&self, _: SourceDefinition) -> Result<(), String> {
        Ok(())
    }
    fn baseline(&self, _: &SourceToken, _: u64, _: &[SourceChange]) -> Result<(), String> {
        Ok(())
    }
    fn loss(&self, _: &SourceToken) -> Result<(), String> {
        Ok(())
    }
    fn changes(&self, _: &SourceToken, _: u64, changes: &[SourceChange]) -> Result<(), String> {
        let mut edges = self.0.lock().unwrap();
        for change in changes {
            assert_eq!(change.control_id, "toggle_in_toggle");
            let InputValue::Button(pressed) = change.value else {
                panic!("Expected a button")
            };
            if edges.last().copied().unwrap_or(false) != pressed {
                edges.push(pressed);
            }
        }
        Ok(())
    }
}

fn browser_assets() -> &'static [BrowserAsset] {
    let dist = Path::new("../../apps/browser-companion/dist");
    let mut files = vec![dist.join("index.html")];
    files.extend(
        fs::read_dir(dist.join("assets"))
            .expect("Run pnpm browser:build first")
            .map(|entry| entry.unwrap().path()),
    );
    // The production server accepts static assets. This test binary is a
    // single-use process, so keep its immutable, built files for its lifetime.
    let mut assets = Vec::new();
    for path in files {
        let (route, mime) = match path.extension().and_then(|ext| ext.to_str()) {
            Some("html") => ("/".to_owned(), "text/html"),
            Some("js") => (
                format!("/assets/{}", path.file_name().unwrap().to_str().unwrap()),
                "text/javascript",
            ),
            Some("css") => (
                format!("/assets/{}", path.file_name().unwrap().to_str().unwrap()),
                "text/css",
            ),
            _ => continue,
        };
        assets.push(BrowserAsset {
            path: route.leak(),
            mime,
            bytes: fs::read(path).unwrap().leak(),
        });
    }
    assets.leak()
}

#[test]
#[ignore = "Requires pnpm browser:build and Playwright Chromium"]
fn browser_stall_preserves_feedback_age_and_input_lease() {
    let directory = tempfile::tempdir().unwrap();
    let inputs = Arc::new(Inputs::default());
    let hub = Hub::new("loopback".into(), inputs.clone());
    let server =
        ServerRuntime::with_ephemeral_browser(hub.clone(), directory.path().into(), browser_assets())
            .unwrap();
    server
        .start(ServerConfig {
            bind: "127.0.0.1:0".parse().unwrap(),
            advertised_host: "127.0.0.1".into(),
            discovery: false,
        })
        .unwrap();
    let mut publication: Value =
        serde_json::from_str(include_str!("fixtures/compiled-toggle-publication.json")).unwrap();
    publication["command"] = json!("companion_publish");
    hub.command(&publication).unwrap();
    let hash = publication["publicationHash"].as_str().unwrap();
    let offer = hub
        .command(&json!({"command":"companion_pair_offer","kind":"browser","autoApprove":true}))
        .unwrap();
    let mut browser = Command::new("node")
        .arg("../../tests/ui/browser-feedback-stall.mjs")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut writer = browser.stdin.take().unwrap();
    writeln!(
        writer,
        "{}",
        json!({"url":server.browser_url().unwrap(),
        "certificate":server.browser_certificate().unwrap(),"secret":offer["secret"]})
    )
    .unwrap();
    let mut token = None;
    for line in BufReader::new(browser.stdout.take().unwrap()).lines() {
        let command = line.unwrap();
        match command.as_str() {
            "assign" => {
                let peers = hub.resource_companions();
                assert_eq!(peers.len(), 1);
                hub.command(&json!({"command":"companion_assign","instanceId":PANEL,
                    "companionId":peers[0].companion_id,"publicationHash":hash}))
                    .unwrap();
                hub.configure_feedback(
                    PANEL,
                    hash,
                    &[FeedbackBinding {
                        channel_id: CHANNEL.into(),
                        output_id: CHANNEL.into(),
                    }],
                )
                .unwrap();
            }
            "delayed" | "fresh" => {
                let current = hub.feedback_token(PANEL).unwrap();
                assert_eq!(
                    &current,
                    token.get_or_insert(current.clone()),
                    "Session changed during stall"
                );
                let sample = FeedbackSample {
                    channel_id: CHANNEL.into(),
                    output_id: CHANNEL.into(),
                    unit: "boolean".into(),
                    status: FeedbackStatus::Fresh,
                    value: Some(FeedbackValue::Boolean(true)),
                    provenance: FeedbackProvenance::GameConfirmed,
                    source_kind: FeedbackSource::Simulator,
                    source_age_ms: 0,
                    range: None,
                };
                hub.publish_feedback(&current, &[sample], FeedbackMode::Delta, hub.now_ms())
                    .unwrap();
            }
            "press" | "release" => {
                let expected: &[bool] = if command == "press" {
                    &[true]
                } else {
                    &[true, false]
                };
                let deadline = Instant::now() + Duration::from_secs(3);
                while inputs.0.lock().unwrap().as_slice() != expected {
                    assert!(
                        Instant::now() < deadline,
                        "Expected {expected:?}, saw {:?}",
                        inputs.0.lock().unwrap()
                    );
                    thread::sleep(Duration::from_millis(10));
                }
            }
            _ => panic!("Unexpected browser action"),
        }
        writeln!(writer, "ok").unwrap();
    }
    assert!(browser.wait().unwrap().success());
    server.stop();
    assert!(token.is_some());
    assert_eq!(*inputs.0.lock().unwrap(), [true, false]);
    assert!(hub.feedback_token(PANEL).is_err());
}
