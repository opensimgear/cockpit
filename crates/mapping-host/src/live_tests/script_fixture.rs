use super::*;
use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};
const STARTUP_ADMITTED: &str = "fixture-startup-admitted";
const STARTUP_ATTEMPTS: usize = 8;
const RESPONSE_TIMEOUT: &str =
    "Script helper response exceeded 100 ms; evaluation is limited to 5 ms.";
const CLEANED_HEARTBEAT: &str = "Mapping heartbeat expired; fallback submitted and ownership released. Fallback recovery completed; mapping remains stopped.";

pub(super) fn helper() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(|| {
        if let Some(path) = std::env::var_os("OSG_TEST_LOGIC_WORKER") {
            let path = PathBuf::from(path);
            assert!(path.is_file());
            return path;
        }
        // Plain cargo test also runs the real helper. A distinct target avoids
        // waiting on the parent cargo process's build lock.
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let target = std::env::temp_dir().join("opensimgear-mapping-script-test-helper");
        let status = std::process::Command::new(env!("CARGO"))
            .args(["build", "--locked", "--manifest-path"])
            .arg(root.join("crates/logic/Cargo.toml"))
            .args(["--bin", "osg-logic", "--target-dir"])
            .arg(&target)
            .status()
            .unwrap();
        assert!(status.success());
        target.join("debug").join(if cfg!(windows) {
            "osg-logic.exe"
        } else {
            "osg-logic"
        })
    })
}
fn scripted(
    source: &str,
) -> (
    Service,
    tempfile::TempDir,
    Profile,
    Vec<Assignment>,
    Arc<Mutex<State>>,
) {
    let (mut service, root, mut profile, assignments, state) = setup();
    // The marker is committed atomically with the original startup transaction.
    // A later timer fault must never be mistaken for a failed initial callback.
    let source = if source.contains("fn on_start(ctx)") {
        format!(
            "{}\nfn on_start(ctx) {{ let result = fixture_on_start(ctx); if !result.contains(\"logs\") {{ result.logs = []; }} result.logs.push(\"{STARTUP_ADMITTED}\"); result }}",
            source.replacen("fn on_start(ctx)", "fn fixture_on_start(ctx)", 1)
        )
    } else {
        source.into()
    };
    profile.scripts = vec![serde_json::from_value(json!({
        "id":"logic", "source":source,
        "inputs":[{"kind":"source","role":"left","control":"trigger"},{"kind":"source","role":"right","control":"trigger"}],
        "outputs":[{"id":"result","output":{"target":"main","control":{"kind":"button","index":1}}}]
    })).unwrap()];
    service.store().unwrap().save(&profile).unwrap();
    service.script_factory = Arc::new(|source| osg_logic::worker::Worker::spawn(helper(), source));
    service
        .request(&json!({"command":"mapping_virtual_enable","enabled":true}))
        .unwrap();
    (service, root, profile, assignments, state)
}
const DIRECT: &str = r#"
fn on_start(ctx) { transaction(#{}, [button("result",false)], []) }
fn on_event(ctx) { transaction(#{}, [button("result",ctx.inputs.left.trigger.value)], []) }
fn on_timer(ctx) { transaction(ctx.state,[],[]) }
"#;
fn start(service: &Service, profile: &Profile, state: &Arc<Mutex<State>>) -> Value {
    let mut failed_token = None;
    for attempt in 1..=STARTUP_ATTEMPTS {
        let started = service
            .request(&json!({"command":"mapping_virtual_start","profileId":profile.id}))
            .unwrap();
        assert_ne!(
            failed_token.as_ref(),
            Some(&started["token"]),
            "A fresh fixture admission must have a different native owner"
        );
        let ready = wait_for(service, |v| {
            v["scripts"][0]["pending"] == 0 && v["scripts"][0]["inflight"] == false
        });
        let script = &ready["scripts"][0];
        if script["fault"].is_null() {
            assert!(
                script["logs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|log| log == STARTUP_ADMITTED),
                "The actual startup transaction must be admitted before fixture input: {ready}"
            );
            return started["token"].clone();
        }
        assert!(
            script["fault"] == RESPONSE_TIMEOUT
                && script["logs"] == json!([])
                && script["started"] == true
                && script["timers"] == 0,
            "Only an uncommitted initial callback deadline may retry fixture admission: {ready}"
        );
        // Production correctly rejects even a queued reply after 100 ms. Before
        // any fixture input, Stop must fully release this failed run's output.
        if let Err(error) = service.request(&json!({"command":"mapping_stop"})) {
            // Feeder expiry may complete fallback/release before Stop reaches
            // it. Production still returns that diagnostic after successful
            // cleanup. No other Stop error authorizes a fixture retry.
            assert_eq!(error, CLEANED_HEARTBEAT, "Unresolved fixture cleanup");
        }
        let stopped = service
            .request(&json!({"command":"mapping_status"}))
            .unwrap();
        assert!(
            stopped["running"] == false
                && stopped["ready"] == false
                && stopped["recoveryRequired"] == false
                && stopped["outputRecovery"]["required"] == false
                && stopped["token"].is_null()
                && stopped["scripts"][0]["logs"] == json!([])
                && stopped["scripts"][0]["timers"] == 0,
            "Failed fixture cleanup remains unresolved: {stopped}"
        );
        let record =
            osg_virtual_controller::output_journal::inspect(&service.recovery_path().unwrap())
                .unwrap()
                .expect("A completed failed startup retains its clean native journal");
        assert_eq!(
            record.phase,
            osg_virtual_controller::output_journal::Phase::Clean
        );
        assert_eq!(
            serde_json::to_value(&record.token).unwrap(),
            started["token"]
        );
        let bindings = service.settings.lock().unwrap().value.targets[&profile.id].clone();
        assert_eq!(
            serde_json::to_value(&record.bindings).unwrap(),
            serde_json::to_value(&bindings).unwrap()
        );
        {
            let state = state.lock().unwrap();
            for binding in &bindings {
                let acquire = format!("acquire:{}", binding.slot);
                let release = format!("release:{}", binding.slot);
                let submit = format!("submit:{}:", binding.slot);
                let calls = state
                    .calls
                    .iter()
                    .filter(|call| {
                        **call == acquire || **call == release || call.starts_with(&submit)
                    })
                    .collect::<Vec<_>>();
                let acquired = calls.iter().filter(|call| ***call == acquire).count();
                assert!(acquired > 0);
                assert_eq!(
                    acquired,
                    calls.iter().filter(|call| ***call == release).count(),
                    "Every failed owner must release slot {} before fresh Start",
                    binding.slot
                );
                assert_eq!(*calls.last().unwrap(), &release);
                let fallback = format!(
                    "{submit}{}",
                    binding.report(&binding.fallback()).unwrap().words[18]
                );
                assert_eq!(
                    *calls[calls.len() - 2],
                    fallback,
                    "The released slot must have acknowledged its actual fallback"
                );
            }
        }
        let assignments = service
            .store()
            .unwrap()
            .load_assignments(&profile.id)
            .unwrap();
        assert!(
            service
                .request(
                    &json!({"command":"mapping_simulate","token":started["token"],
            "source":assignments[0].source,"changes":[]})
                )
                .is_err(),
            "A stopped fixture token must reject input before a fresh Start"
        );
        failed_token = Some(started["token"].clone());
        assert!(attempt < STARTUP_ATTEMPTS, "Initial script callback missed its strict deadline on every fresh fixture admission: {ready}");
    }
    unreachable!("Every bounded fixture admission either returned or failed")
}
fn press(service: &Service, token: &Value, assignment: &Assignment, pressed: bool) {
    service
        .request(
            &json!({"command":"mapping_simulate","token":token,"source":assignment.source,
        "changes":[{"control":"trigger","value":{"kind":"button","value":pressed}}]}),
        )
        .unwrap();
}
fn submitted(state: &Arc<Mutex<State>>, expected: &str) {
    let until = Instant::now() + Duration::from_secs(3);
    loop {
        let calls = state.lock().unwrap().calls.clone();
        if calls
            .iter()
            .filter(|call| call.starts_with("submit:1:"))
            .last()
            .is_some_and(|call| call == expected)
        {
            return;
        }
        assert!(Instant::now() < until, "Missing {expected}: {calls:?}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
