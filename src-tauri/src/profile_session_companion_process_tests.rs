//! Reopen the protected Hub and the profile journal after process loss.
//! No process shares a Hub, resource inventory, credentials or profile host.
use super::*;
use crate::profile_session::{ApplyPhase, Coordinator, OwnedRun, State};
use osg_companion_service::persistence::{NativeSealer, SealedSqliteStore};
use osg_mapping_host::companions::CompanionProvider;
use std::{path::Path, time::Duration};

const CHILD: &str = "OSG_TEST_NATIVE_PANEL_INTERRUPTION";
const INTERRUPTED: i32 = 76;
const JOURNAL: &str = "profile-session.json";

pub(super) fn capabilities() -> Value {
    json!({"version":1,"id":"browser-raster-v1","rasterFormats":["rgb565le-a8"],
        "maxWidth":2048,"maxHeight":2048,"maxFrames":4096,"maxAssetBytes":2097152,
        "maxTotalBytes":8388608,"maxResidentBytes":67108864,"motion":true,"audio":true,
        "audioFormats":["wav-pcm16"]})
}

// Ordinary test runs must not create persistent credentials in a developer's
// keyring. Run the same case with a disposable native store in qualification.
struct FixtureSealer;
impl NativeSealer for FixtureSealer {
    fn available(&self) -> Result<(), String> {
        Ok(())
    }
    fn seal(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        osg_companion_service::persistence::test_support::seal(bytes)
    }
    fn unseal(&self, bytes: &[u8]) -> Result<Vec<u8>, String> {
        osg_companion_service::persistence::test_support::unseal(bytes)
    }
}

fn open(directory: &Path, provider: Arc<CompanionProvider>, create: bool) -> Hub {
    let path = directory.join("companions");
    if std::env::var("OSG_PROFILE_RESTART_NATIVE_KEYRING").as_deref() == Ok("1") {
        return if create {
            Hub::open(path, provider).unwrap()
        } else {
            Hub::open_existing(path, provider)
                .unwrap()
                .expect("missing protected companion host")
        };
    }
    let store = Arc::new(SealedSqliteStore::with_sealer(
        path.join("companion-host-state.dpapi"),
        Arc::new(FixtureSealer),
    ));
    if create {
        Hub::with_storage(store, provider).unwrap()
    } else {
        Hub::with_existing_storage(store, provider)
            .unwrap()
            .expect("missing sealed companion host")
    }
}

fn publication(title: &str) -> PublicationUpload {
    use sha2::{Digest, Sha256};
    let mut upload: PublicationUpload = serde_json::from_str(include_str!(
        "../../crates/companion-service/tests/fixtures/compiled-toggle-publication.json"
    ))
    .unwrap();
    upload.canonical_document = upload
        .canonical_document
        .replace(r#""title":"Toggle""#, &format!(r#""title":"{title}""#));
    upload.publication_hash = format!(
        "sha256:{:x}",
        Sha256::digest(upload.canonical_document.as_bytes())
    );
    upload
}

pub(super) fn provision(
    directory: &Path,
    provider: Arc<CompanionProvider>,
) -> (Hub, Publication, Publication, String) {
    let (hub, token) = pair_hub(open(directory, provider, true));
    let publish = |title| {
        let upload = publication(title);
        let validated = Publication::validate(upload.clone()).unwrap();
        let mut command = serde_json::to_value(upload).unwrap();
        command["command"] = json!("companion_publish");
        command["saveAsLatest"] = json!(false);
        hub.command(&command).unwrap();
        validated
    };
    let original = publish("Original");
    let desired = publish("Profile");
    let external = publish("Operator");
    assert_ne!(original.publication_hash, desired.publication_hash);
    assert_ne!(external.publication_hash, desired.publication_hash);
    assert_ne!(external.publication_hash, original.publication_hash);
    assign(&hub, &original.publication_hash);
    (hub, original, desired, token)
}

fn assign(hub: &Hub, hash: &str) {
    hub.command(
        &json!({"command":"companion_assign","instanceId":"instance",
        "companionId":"screen","publicationHash":hash}),
    )
    .unwrap();
}

fn current(hub: &Hub) -> Value {
    hub.assignment_snapshot(&["instance".into()]).unwrap()["assignments"][0].clone()
}

fn frame(session: &Value) -> Value {
    json!({"version":1,"type":"input","clientId":session["clientId"],
        "sessionId":session["sessionId"],"generation":session["generation"],
        "publicationHash":session["publicationHash"],"sequence":"1",
        "changes":[{"controlId":"toggle_in_toggle","value":true}]})
}

fn crash(root: &Path, late: &Value) -> ! {
    // Pass only the stale frame to the parent, never the secret.
    std::fs::write(
        root.join("late-input.json"),
        serde_json::to_vec(late).unwrap(),
    )
    .unwrap();
    // Bypass every Rust destructor, including the peer and coordinator.
    std::process::exit(INTERRUPTED)
}

pub(super) fn before_baseline(root: &Path, session: &Value) {
    if std::env::var(CHILD).as_deref() == Ok("acquired") {
        // The new assignment is visible to the authenticated peer, but no
        // baseline has been sent yet. Activation cannot have reached Start.
        crash(root, &frame(session));
    }
}

fn interrupt(root: &Path, stage: &str) -> ! {
    let fixture = NativeFixture::start(Duration::ZERO, Some(root));
    let mut coordinator = Coordinator::new(fixture.host(), Some(root.join(JOURNAL)));
    coordinator.apply(fixture.candidate(false)).unwrap();
    assert_eq!(coordinator.status().state, State::Running);
    assert_eq!(
        current(&fixture.hub)["publicationHash"],
        fixture.desired.publication_hash
    );
    let session = fixture.peer_session.lock().unwrap().clone();
    assert_eq!(session["publicationHash"], fixture.desired.publication_hash);
    let mut input = frame(&session);
    let result = fixture
        .hub
        .handle_wire(input.clone(), "peer", fixture.hub.now_ms());
    assert_eq!(result["ok"], true, "{result}");
    let held = fixture
        .companions
        .profile_provider()
        .inspect("instance")
        .unwrap();
    assert_eq!(held["companionControls"][0]["value"]["native"], 1);
    input["sequence"] = json!("2");
    input["changes"][0]["value"] = json!(false);
    if stage == "restored" {
        coordinator.fail_save_when_clearing_owned_run();
        let error = coordinator.stop().unwrap_err();
        assert!(
            error.contains("Injected profile journal cleanup failure"),
            "{error}"
        );
        assert_eq!(
            current(&fixture.hub)["publicationHash"],
            fixture.original.publication_hash
        );
    }
    crash(root, &input)
}

fn inspect(root: &Path, stage: &str, recovered: bool) {
    let controllers = Arc::new(osg_controller_input::ControllerService::new(None, false));
    let clock = controllers.clone();
    let provider = Arc::new(CompanionProvider::new(Arc::new(move || {
        clock.stream_page("", 0).captured_us
    })));
    let hub = open(root, provider.clone(), false);
    let companions = Arc::new(crate::companion_host::Runtime::with_profile_metadata(
        hub.clone(),
        provider.clone(),
        root.join("companions"),
    ));
    let games = Arc::new(crate::games::GamesRuntime::test_runtime(
        Arc::new(|_| json!({"ok":false})),
        crate::games::Paths::in_directory(root),
        Arc::new(crate::game_discovery::NativePlatform),
    ));
    let resources = Arc::new(crate::profile_resources::Runtime::new(
        None,
        Arc::new(|_| vec![]),
        false,
    ));
    let host = NativeProfileHost::new(
        resources.clone(),
        controllers.clone(),
        games.clone(),
        companions.clone(),
        Arc::new(crate::gateways::ProfilePanelIo::empty()),
        false,
        Arc::new(AtomicU64::new(1)),
    );
    let journal = root.join(JOURNAL);
    let read = || {
        serde_json::from_slice::<Value>(
            &osg_persistence::test_support::read_evidence(&journal, "recovery-profile").unwrap(),
        )
        .unwrap()
    };
    let expected = if stage == "operator" {
        "Operator"
    } else {
        "Original"
    };
    let mut coordinator = Coordinator::new(host, Some(journal.clone()));
    assert!(coordinator.status().owner.is_none());
    let assert_disarmed = || {
        let inventory = provider.resource_inventory();
        assert_eq!(inventory.len(), 1);
        assert!(!inventory[0].online && !inventory[0].baseline_ready);
        let descriptor = provider.inspect("instance").unwrap();
        assert_eq!(
            descriptor["companionControls"][0]["capability"]["id"],
            "toggle_in_toggle"
        );
        assert!(
            descriptor["companionControls"][0]["value"].is_null(),
            "{descriptor}"
        );
    };
    assert_disarmed();
    if !recovered {
        assert_eq!(coordinator.status().state, State::RecoveryNeeded);
        assert!(coordinator.check_apply().is_err());
        let saved = read();
        let run: OwnedRun = if stage == "acquired" {
            assert!(saved["active"].is_null());
            let pending: OwnedRun =
                serde_json::from_value(saved["pending"]["incoming"].clone()).unwrap();
            assert!(pending.attempted.contains(&ApplyPhase::Acquire));
            assert!(!pending.attempted.contains(&ApplyPhase::Start));
            pending
        } else {
            assert!(saved["pending"].is_null());
            serde_json::from_value(saved["active"].clone()).unwrap()
        };
        assert!(!coordinator.validates(&run.owner));
        let capture = receipts(&run.receipts).unwrap();
        assert_eq!(capture.len(), 1);
        let before = if stage == "restored" {
            "Original"
        } else {
            "Profile"
        };
        assert_eq!(
            current(&hub)["publicationHash"],
            publication(before).publication_hash
        );
        if stage != "restored" {
            hub.validate_profile_assignment_owner(&capture[0].1)
                .unwrap();
        }
        let expired =
            serde_json::from_slice(&std::fs::read(root.join("late-input.json")).unwrap()).unwrap();
        let rejected = hub.handle_wire(expired, "peer", hub.now_ms());
        assert_eq!(rejected["ok"], false, "{rejected}");
        if stage == "operator" {
            assign(&hub, &publication("Operator").publication_hash);
        }
        coordinator.recover().unwrap();
        assert!(hub
            .validate_profile_assignment_owner(&capture[0].1)
            .is_err());
    }
    coordinator.poll().unwrap();
    assert_eq!(coordinator.status().state, State::Stopped);
    assert!(coordinator.status().owner.is_none());
    assert_eq!(
        current(&hub)["publicationHash"],
        publication(expected).publication_hash
    );
    assert_disarmed();
    let cleared = read();
    assert!(cleared["active"].is_null() && cleared["pending"].is_null());
    drop(coordinator);
    resources.shutdown();
    games.shutdown();
    companions.shutdown();
    controllers.shutdown();
}

#[test]
fn native_companion_process_loss_restores_only_the_recorded_owner() {
    if let Ok(stage) = std::env::var(CHILD) {
        interrupt(&std::env::current_dir().unwrap(), &stage);
    }
    let name = std::thread::current().name().unwrap().to_owned();
    for stage in ["acquired", "active", "operator", "restored"] {
        let directory = crate::test_directory();
        let root = directory.path();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", &name, "--nocapture"])
            .current_dir(root)
            .env(CHILD, stage)
            .env("TMPDIR", root)
            .env("TEMP", root)
            .env("TMP", root)
            .output()
            .unwrap();
        assert_eq!(
            child.status.code(),
            Some(INTERRUPTED),
            "{stage}: {} {}",
            String::from_utf8_lossy(&child.stdout),
            String::from_utf8_lossy(&child.stderr)
        );
        inspect(root, stage, false);
        inspect(root, stage, true);
        eprintln!("Verified companion restart after {stage}");
    }
}
