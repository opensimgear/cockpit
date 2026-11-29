use super::tests::{event, setup};
use super::*;
use std::sync::{mpsc, Arc, Barrier};
use std::time::{Duration, Instant};

#[test]
fn concurrent_writers_preserve_rows_and_search_index() {
    let (_dir, db) = setup();
    let mut connection = db.connection().unwrap();
    let lock = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .unwrap();
    let start = Arc::new(Barrier::new(5));
    let (contended, observed) = mpsc::channel();
    let threads: Vec<_> = (0..4)
        .map(|worker| {
            let db = db.clone();
            let start = start.clone();
            let mut contended = Some(contended.clone());
            std::thread::spawn(move || {
                start.wait();
                for index in 0..10 {
                    // Retry the same identity and timestamp, just as a caller
                    // must after the bounded writer budget reports SQLITE_BUSY.
                    let batch = [event(&format!("worker{worker} item{index}"))];
                    let deadline = Instant::now() + Duration::from_secs(10);
                    loop {
                        match db.activity_append(&batch) {
                            Ok(()) => break,
                            Err(error) if error.contains("busy") && Instant::now() < deadline => {
                                if let Some(contended) = contended.take() {
                                    contended.send(()).unwrap();
                                }
                                std::thread::sleep(Duration::from_millis(5));
                            }
                            Err(error) => panic!("Concurrent activity append failed: {error}"),
                        }
                    }
                }
            })
        })
        .collect();
    drop(contended);
    start.wait();
    // Exercise real contention on every run, including fast developer machines.
    // A channel makes release depend on observed busy results, not a sleep.
    for _ in 0..4 {
        observed.recv_timeout(Duration::from_secs(5)).unwrap();
    }
    drop(lock);
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(
        db.activity_query(&ActivityQuery::default()).unwrap().total,
        40
    );
    for worker in 0..4 {
        assert_eq!(
            db.activity_query(&ActivityQuery {
                search: format!("worker{worker}"),
                ..Default::default()
            })
            .unwrap()
            .total,
            10
        );
    }
    db.integrity_check().unwrap();
}
