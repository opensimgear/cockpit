use super::*;
use crate::hid::recording::Store;

const REPORTS: u64 = 60_000;

struct Traffic {
    packets: mpsc::Receiver<Vec<u8>>,
    consumer: thread::Thread,
    delivered: bool,
}

impl Reader for Traffic {
    fn poll(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, Value> {
        // Re-entering poll acknowledges that Session has published the prior report.
        if self.delivered {
            self.consumer.unpark();
            self.delivered = false;
        }
        match self.packets.recv_timeout(timeout) {
            Ok(bytes) => {
                self.delivered = true;
                Ok(Some(bytes))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(json!({"kind":"offline"})),
        }
    }
    fn project(&self, _: &[u8]) -> Value {
        json!({})
    }
    fn get(&mut self, _: &Get, _: Duration) -> Result<Value, Value> {
        Err(json!({"kind":"unsupported"}))
    }
}

fn packet(id: u8, sequence: u64) -> Vec<u8> {
    let mut bytes = vec![id; 64];
    bytes[1..9].copy_from_slice(&sequence.to_le_bytes());
    bytes
}

fn field(row: &Value, key: &str) -> u64 {
    row[key].as_str().unwrap().parse().unwrap()
}

fn exercise(id: u8, start: Instant, stalled: bool) -> Value {
    let (tx, rx) = mpsc::sync_channel(1024);
    let consumer = thread::current();
    let session = Session::start_with_detail(
        json!({"records":[],"provenance":{"source":"synthetic"}}),
        move || {
            Ok(Box::new(Traffic {
                packets: rx,
                consumer,
                delivered: false,
            }))
        },
    )
    .unwrap();
    let clock = session.history.lock().unwrap().clock.unwrap();
    let mut store = Store::default();
    let request = json!({"interfaceId":format!("load-{id}"),"generation":"test","maxRecords":128,"maxBytes":65536});
    if stalled {
        session.record_start(&mut store, &request).unwrap();
    }
    let producer = thread::spawn(move || {
        for sequence in 1..=REPORTS {
            let due = start + Duration::from_millis(sequence);
            thread::sleep(due.saturating_duration_since(Instant::now()));
            tx.try_send(packet(id, sequence)).unwrap_or_else(|e| {
                panic!(
                    "interface {id}, source sequence {sequence}, lateness {:?}: {e}",
                    due.elapsed()
                )
            });
        }
        tx
    });
    if stalled {
        thread::sleep(
            (start + Duration::from_millis(REPORTS)).saturating_duration_since(Instant::now()),
        );
        while field(&session.status(), "latest") < REPORTS {
            assert!(start.elapsed() < Duration::from_secs(75));
            thread::sleep(Duration::from_millis(2));
        }
    }
    let mut after = 0;
    let mut latency = Vec::new();
    let mut jitter = Vec::new();
    let mut previous: Option<u64> = None;
    while after < REPORTS {
        assert!(Instant::now() < start + Duration::from_secs(75));
        let page = session.page_limit(after, 128).unwrap();
        assert!(
            page["terminal"].is_null(),
            "generation ended at {after}: {}",
            page["terminal"]
        );
        let read = clock.elapsed().as_micros() as u64;
        if stalled && after == 0 {
            assert_eq!(page["gap"], true);
            after = field(&page, "oldest") - 1;
            assert_eq!(after, REPORTS - 4096);
        } else {
            assert_eq!(page["gap"], false);
        }
        for row in page["reports"].as_array().unwrap() {
            after += 1;
            assert_eq!(field(row, "sequence"), after);
            assert_eq!(row["wireHex"], hex(&packet(id, after)));
            let at = field(row, "receivedUs");
            latency.push(read - at);
            if let Some(last) = previous {
                jitter.push((at - last).abs_diff(1000u64));
            }
            previous = Some(at);
        }
        if !stalled && page["hasMore"] == false && after < REPORTS {
            thread::park_timeout(Duration::from_millis(10));
        }
    }
    let _keep_open = producer.join().unwrap();
    let status = session.status();
    assert_eq!(status["retainedRecords"], 4096);
    assert!(status["retainedBytes"].as_u64().unwrap() <= 8 * 1024 * 1024);
    if stalled {
        let archive = store
            .request("controller_hid_record_status", &request)
            .unwrap();
        let sealed = &archive["result"];
        assert_eq!(sealed["reason"]["kind"], "capacity", "{archive}");
        assert!(sealed["bytes"].as_u64().unwrap() <= 65536);
        assert!(sealed["recordCount"].as_u64().unwrap() <= 128);
    }
    let closing = Instant::now();
    drop(session);
    let stop = closing.elapsed();
    assert!(stop < Duration::from_secs(1));
    latency.sort_unstable();
    jitter.sort_unstable();
    let p99 = |values: &[u64]| values[(values.len() * 99).div_ceil(100) - 1];
    json!({"interface":id,"stalled":stalled,"received":REPORTS,"read":latency.len(),
        "readerLatencyP99Us":p99(&latency),"arrivalJitterP99Us":p99(&jitter),
        "retainedBytes":status["retainedBytes"],"stopUs":stop.as_micros()})
}

#[test]
#[ignore = "two 60-second HID qualification workloads"]
fn sustained_native_receive_qualification() {
    let mut misses = Vec::new();
    for stalled in [false, true] {
        let start = Instant::now() + Duration::from_millis(500);
        let runs: Vec<_> = (0..4)
            .map(|id| thread::spawn(move || exercise(id, start, stalled)))
            .collect();
        for run in runs {
            let measurement = run.join().unwrap();
            println!("H9_MEASUREMENT {measurement}");
            if !stalled && measurement["readerLatencyP99Us"].as_u64().unwrap() > 10_000 {
                misses.push(measurement);
            }
        }
    }
    assert!(
        misses.is_empty(),
        "Fast-reader p99 exceeded 10 ms: {misses:?}"
    );
}
