use super::*;
use osg_mapping::engine::{Counter, RunToken};
fn python() -> std::path::PathBuf {
    std::env::var_os("OSG_TEST_PYTHON")
        .map(Into::into)
        .unwrap_or_else(|| {
            if cfg!(windows) {
                "python".into()
            } else {
                "python3".into()
            }
        })
}
fn spawn(code: &str) -> Result<Worker, String> {
    Worker::spawn(
        &python(),
        &["-u".into(), "-c".into(), code.into()],
        "fixture",
        Duration::from_millis(500),
    )
}
fn message() -> Message {
    Message::Stop {
        token: RunToken {
            session: uuid::Uuid::new_v4().to_string(),
            generation: Counter(1),
        },
    }
}
#[test]
fn terminal_reply_wakes_current_and_late_watchers_before_child_exit() {
    let mut worker = spawn("print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\nimport sys,time\ntime.sleep(.05)\nprint('{\"fatal\":true,\"error\":\"fixture fault\"}',flush=True)\nsys.stdin.readline()\n").unwrap();
    let (sent, received) = mpsc::channel();
    worker.watch_fault(Arc::new(move || {
        let _ = sent.send(());
    }));
    received.recv_timeout(Duration::from_secs(2)).unwrap();
    assert!(worker.alive());
    assert!(!worker.healthy());
    assert_eq!(worker.exit_error(), "fixture fault");

    let (sent, received) = mpsc::channel();
    worker.watch_fault(Arc::new(move || {
        let _ = sent.send(());
    }));
    received.try_recv().unwrap();
    worker.terminate();
    assert!(!worker.alive());
}
#[test]
fn request_failures_identify_timeout_eof_reader_loss_and_retained_child() {
    let hello = "print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\n";
    let mut timed = spawn(&format!(
        "{hello}import sys,time\nsys.stdin.readline()\ntime.sleep(2)\n"
    ))
    .unwrap();
    let pid = timed.process_id();
    timed.response_timeout(Duration::from_millis(40));
    let error = timed
        .request(&Message::Renew {
            token: message().token().clone(),
            sequence: Counter(9),
        })
        .unwrap_err();
    assert!(
        error.starts_with("Output helper response timed out."),
        "{error}"
    );
    assert!(
        error.contains("request=renew sequence 9; budget=40 ms; elapsed="),
        "{error}"
    );
    assert!(
        error.contains(&format!("pid={pid}; child=running")),
        "{error}"
    );
    assert!(error.chars().count() <= 512);
    assert!(!timed.alive());

    let mut exited = spawn(&format!("{hello}import sys\nsys.exit(7)\n")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while exited.alive() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!exited.alive());
    let error = exited.request(&message()).unwrap_err();
    assert!(error.starts_with("Output helper exited."), "{error}");
    assert!(
        error.contains("child=exited (") && error.contains('7'),
        "{error}"
    );
    assert!(
        error.contains("request=stop; budget=500 ms; elapsed="),
        "{error}"
    );

    let mut disconnected = spawn(&format!("{hello}import time\ntime.sleep(2)\n")).unwrap();
    let (sender, receiver) = mpsc::sync_channel(1);
    disconnected.incoming = receiver;
    drop(sender);
    let error = disconnected.request(&message()).unwrap_err();
    assert!(
        error.starts_with("Output helper reply reader disconnected."),
        "{error}"
    );
    assert!(error.contains("child=running"), "{error}");
    assert!(!disconnected.alive());
}
#[test]
fn report_failure_keeps_sequence_and_bounds_untrusted_diagnostic() {
    let mut worker = spawn("print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\nimport sys,json\nmsg=json.loads(sys.stdin.readline())\nprint(json.dumps({'ok':False,'token':msg['token'],'error':'x'*700}),flush=True)\n").unwrap();
    let token = message().token().clone();
    let binding = crate::vjoy::tests::binding();
    let report = osg_mapping::engine::Report {
        session: token.session.clone(),
        run_generation: token.generation,
        sequence: Counter(17),
        at_us: Counter(1),
        target: binding.target.clone(),
        reason: osg_mapping::engine::ReportReason::Change,
        state: binding.fallback(),
    };
    let error = worker
        .request(&Message::Report { token, report })
        .unwrap_err();
    assert!(error.starts_with(&"x".repeat(256)), "{error}");
    assert!(
        error.contains("request=report sequence 17; budget=500 ms; elapsed="),
        "{error}"
    );
    assert!(
        error.contains("pid=") && error.contains("child="),
        "{error}"
    );
    assert!(error.chars().count() <= 512);
    assert!(!worker.alive());
}
#[test]
fn asynchronous_worker_fault_is_preserved_for_requests_and_already_exited_children() {
    let hello = "print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\n";
    let fault = "print('{\"fatal\":true,\"ok\":false,\"active\":false,\"error\":\"Mapping heartbeat expired\"}',flush=True)\n";
    let mut worker = spawn(&format!("{hello}import sys\nsys.stdin.readline()\n{fault}")).unwrap();
    assert!(
        worker
            .request(&message())
            .unwrap_err()
            .starts_with("Mapping heartbeat expired [request=stop;")
    );
    assert!(!worker.alive());

    let mut worker = spawn(&format!("{hello}{fault}")).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    while worker.alive() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(2));
    }
    assert!(!worker.alive());
    assert_eq!(worker.exit_error(), "Mapping heartbeat expired");
    assert_eq!(worker.exit_error(), "Output helper exited.");

    let mut worker = spawn(&format!(
        "{hello}import sys\nsys.stdin.readline()\nprint('{{\"fatal\":true}}',flush=True)\n"
    ))
    .unwrap();
    assert!(
        worker
            .request(&message())
            .unwrap_err()
            .starts_with("Output helper failed. [request=stop;")
    );
}
#[test]
fn worker_identity_comes_from_the_retained_child_and_does_not_send_requests() {
    let mut worker = spawn("print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\nimport sys\nfor line in sys.stdin:\n raise RuntimeError('identity inspection must not write to the child')\n").unwrap();
    let original = worker.child.id();
    assert_ne!(original, 0);
    for _ in 0..3 {
        assert!(worker.alive());
        assert_eq!(worker.process_id(), original);
        assert_eq!(crate::session::Channel::process_id(&worker), Some(original));
        assert!(worker.incoming.try_recv().is_err());
    }
    worker.terminate();
    assert!(!worker.alive());
    assert_eq!(worker.process_id(), original); // Identity alone never proves liveness.
}
#[test]
fn a_queued_acknowledgement_cannot_extend_an_expired_response_deadline() {
    let mut child = spawn("print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\nimport time\ntime.sleep(2)\n").unwrap();
    let (replies, incoming) = mpsc::sync_channel(1);
    child.incoming = incoming;
    let received = Instant::now() - Duration::from_millis(10);
    replies
        .send(Reply {
            received,
            result: Ok(serde_json::json!({"ok":true})),
        })
        .unwrap();
    // Model a caller resumed after its deadline with the acknowledgement already
    // queued. This is deterministic and does not rely on scheduler timing.
    let expired = Instant::now() - Duration::from_millis(1);
    assert!(
        child
            .reply_before(expired)
            .unwrap_err()
            .contains("reader received it before deadline")
    );
    replies
        .send(Reply {
            received: Instant::now(),
            result: Ok(serde_json::json!({"ok":true})),
        })
        .unwrap();
    assert!(
        child
            .reply_before(expired)
            .unwrap_err()
            .contains("reader received it after deadline")
    );
    child.terminate();
    assert!(!child.alive());
}
#[test]
fn inspector_requests_cannot_use_an_output_worker_or_rebase_an_expired_query() {
    let mut output=spawn("print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\nimport time\ntime.sleep(2)\n").unwrap();
    assert!(
        output
            .inspect_once("nonce", &[3], Instant::now() + Duration::from_millis(250))
            .unwrap_err()
            .contains("not a ready read-only inspector")
    );
    assert!(!output.alive());
    let mut inspector=Worker::spawn(&python(),&["-u".into(),"-c".into(),"print('{\"ok\":true,\"backend\":\"vjoy-inspect-ready\",\"protocol\":1}',flush=True)\nimport time\ntime.sleep(2)\n".into()],
        "vjoy-inspect-ready",Duration::from_secs(3)).unwrap();
    let (queued, incoming) = mpsc::sync_channel(1);
    inspector.incoming = incoming;
    queued
        .send(Reply {
            received: Instant::now(),
            result: Ok(serde_json::json!({"nonce":"nonce","result":{"ok":true,"slots":[]}})),
        })
        .unwrap();
    let (outgoing, writes) = mpsc::sync_channel(1);
    inspector.outgoing = Some(outgoing);
    assert!(
        inspector
            .inspect_once("nonce", &[3], Instant::now() - Duration::from_millis(1))
            .unwrap_err()
            .contains("deadline")
    );
    assert!(writes.try_recv().is_err()); // Not even an expired queued request is sent.
    assert_eq!(
        inspector.incoming.try_recv().unwrap().result.unwrap()["nonce"],
        "nonce"
    );
    assert!(!inspector.alive());
}

#[test]
fn native_activation_has_a_separate_bounded_budget_from_lease_traffic() {
    let hello = "print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\n";
    let code = format!(
        "{hello}import sys,json,time\nfor line in sys.stdin:\n msg=json.loads(line)\n time.sleep(0.15)\n print(json.dumps({{'ok':True,'token':msg['token']}}),flush=True)\n"
    );
    let token = message().token().clone();
    for command in [
        Message::Start {
            token: token.clone(),
            bindings: vec![],
        },
        Message::Recover {
            token: token.clone(),
            bindings: vec![],
        },
    ] {
        let mut child = spawn(&code).unwrap();
        child.response_timeout(Duration::from_millis(40));
        child.request(&command).unwrap();
        // A slow renewal must still fail promptly, even after successful activation.
        assert!(
            child
                .request(&Message::Renew {
                    token: token.clone(),
                    sequence: Counter(1)
                })
                .is_err()
        );
        assert!(!child.alive());
    }
    let mut child = spawn(&format!("{hello}import time\ntime.sleep(2)\n")).unwrap();
    child.response_timeout(Duration::from_millis(40));
    let started = Instant::now();
    assert!(
        child
            .request(&Message::Start {
                token,
                bindings: vec![]
            })
            .is_err()
    );
    assert!(started.elapsed() < Duration::from_millis(1500));
    assert!(!child.alive());
}
#[test]
fn actual_process_checks_handshake_order_eof_oversize_and_deadline() {
    let hello = "print('{\"ok\":true,\"backend\":\"fixture\",\"protocol\":1}',flush=True)\n";
    let mut child = spawn(&format!(
        "{hello}import sys,json\nfor line in sys.stdin:\n print(json.dumps({{'ok':True,'token':json.loads(line)['token']}}),flush=True)\n"
    ))
    .unwrap();
    assert!(child.alive());
    child.request(&message()).unwrap();
    child.request(&message()).unwrap();
    child.terminate();
    assert!(!child.alive());
    assert!(child.request(&message()).is_err());
    for code in [
        "print('{}')".to_owned(),
        "print('x'*70000)".into(),
        "print('broken')".into(),
        format!(
            "{hello}import sys\nfor line in sys.stdin:\n print('{{\"ok\":false,\"error\":\"fixture failure\"}}',flush=True)\n"
        ),
        format!("{hello}import time\ntime.sleep(2)\n"),
    ] {
        match spawn(&code) {
            Err(_) => {}
            Ok(mut child) => {
                assert!(child.request(&message()).is_err());
                assert!(!child.alive());
            }
        }
    }
    assert!(
        Worker::spawn(
            Path::new("missing-osg-worker"),
            &[],
            "fixture",
            Duration::from_millis(1)
        )
        .is_err()
    );
    let mut child = spawn(&format!("{hello}import time\ntime.sleep(2)\n")).unwrap();
    let huge = Message::Start {
        token: RunToken {
            session: "x".repeat(FRAME_LIMIT),
            generation: Counter(1),
        },
        bindings: vec![],
    };
    assert!(child.request(&huge).is_err());
}
