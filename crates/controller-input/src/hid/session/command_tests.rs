use super::*;

struct ExplicitOnly {
    polled: mpsc::Sender<()>,
}
impl Reader for ExplicitOnly {
    fn streams_input(&self) -> bool {
        false
    }
    fn poll(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Value> {
        let _ = self.polled.send(());
        thread::sleep(timeout);
        Ok(None)
    }
    fn project(&self, _: &[u8]) -> Value {
        unreachable!("explicit-only reader cannot deliver input")
    }
    fn get(&mut self, _: &Get, remaining: Duration) -> Result<Value, Value> {
        assert!(!remaining.is_zero());
        Ok(json!({"wireHex":"07"}))
    }
}

fn request() -> Get {
    Get::parse(&json!({"deadlineMs":1000,"maxBytes":1,"kind":"feature",
        "reportId":0,"requestId":"wake"}))
    .unwrap()
}

#[test]
fn explicit_only_generation_parks_and_wakes_for_get_and_drop() {
    let (tx, rx) = mpsc::channel();
    let session = Session::start(move || Ok(Box::new(ExplicitOnly { polled: tx }))).unwrap();
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(50)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    let reply = session.submit(request()).unwrap().wait("a", "g").unwrap();
    assert_eq!(reply["result"]["wireHex"], "07");
    assert_eq!(
        rx.recv_timeout(Duration::from_millis(50)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    let (ended, stopped) = mpsc::channel();
    thread::spawn(move || {
        drop(session);
        ended.send(()).unwrap();
    });
    stopped
        .recv_timeout(Duration::from_secs(1))
        .expect("Drop must wake the parked worker");
}

#[test]
fn parked_generation_rejects_expired_get_without_native_io() {
    let (tx, _rx) = mpsc::channel();
    let session = Session::start(move || Ok(Box::new(ExplicitOnly { polled: tx }))).unwrap();
    let mut expired = request();
    expired.expires = Instant::now();
    let reply = session.submit(expired).unwrap();
    // Wait for the worker, rather than Reply's already expired receive deadline.
    assert_eq!(
        reply
            .rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap_err()["kind"],
        "timeout"
    );
    assert!(!session.busy.load(Ordering::Acquire));
}

struct HeldGet {
    entered: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
    terminal: bool,
}
impl Reader for HeldGet {
    fn streams_input(&self) -> bool {
        false
    }
    fn poll(&mut self, _: Duration) -> Result<Option<Vec<u8>>, Value> {
        panic!("explicit-only generation must not poll")
    }
    fn project(&self, _: &[u8]) -> Value {
        unreachable!()
    }
    fn get(&mut self, _: &Get, _: Duration) -> Result<Value, Value> {
        self.entered.send(()).unwrap();
        self.release.recv_timeout(Duration::from_secs(2)).unwrap();
        if self.terminal {
            Err(json!({"kind":"removed"}))
        } else {
            Ok(json!({"wireHex":"07"}))
        }
    }
}

#[test]
fn parked_get_preserves_busy_terminal_and_revoke_fences() {
    for terminal in [false, true] {
        let (entered, called) = mpsc::channel();
        let (release, held) = mpsc::channel();
        let mut session = Session::start(move || {
            Ok(Box::new(HeldGet {
                entered,
                release: held,
                terminal,
            }))
        })
        .unwrap();
        let reply = session.submit(request()).unwrap();
        called.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(session.submit(request()).err().unwrap().starts_with("Busy"));
        if !terminal {
            session.revoke(json!({"kind":"stale-generation"}));
        }
        release.send(()).unwrap();
        assert_eq!(
            reply.wait("a", "g").unwrap()["result"]["error"]["kind"],
            "offline"
        );
        session.worker.take().unwrap().join().unwrap();
        assert_eq!(
            session.status()["terminal"]["kind"],
            if terminal {
                "removed"
            } else {
                "stale-generation"
            }
        );
        assert!(session
            .submit(request())
            .err()
            .unwrap()
            .starts_with("Offline"));
    }
}

#[test]
fn revoke_wakes_a_parked_worker_without_drop() {
    let (tx, _rx) = mpsc::channel();
    let mut session = Session::start(move || Ok(Box::new(ExplicitOnly { polled: tx }))).unwrap();
    session.revoke(json!({"kind":"removed"}));
    let worker = session.worker.take().unwrap();
    let (ended, stopped) = mpsc::channel();
    thread::spawn(move || ended.send(worker.join().unwrap()).unwrap());
    stopped
        .recv_timeout(Duration::from_secs(1))
        .expect("revoke must wake the parked worker");
}

#[test]
fn parked_get_rejects_completion_after_its_original_deadline() {
    let (entered, called) = mpsc::channel();
    let (release, held) = mpsc::channel();
    let session = Session::start(move || {
        Ok(Box::new(HeldGet {
            entered,
            release: held,
            terminal: false,
        }))
    })
    .unwrap();
    let mut get = request();
    get.expires = Instant::now() + Duration::from_millis(50);
    let reply = session.submit(get).unwrap();
    called.recv_timeout(Duration::from_secs(1)).unwrap();
    assert_eq!(
        reply
            .rx
            .recv_timeout(reply.expires.saturating_duration_since(Instant::now())),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    release.send(()).unwrap();
    assert_eq!(
        reply
            .rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap()
            .unwrap_err()["kind"],
        "timeout"
    );
    assert!(!session.busy.load(Ordering::Acquire));
}
