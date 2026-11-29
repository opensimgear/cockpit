use super::*;

// Never Flush here: it wakes the writer and hides missed asynchronous wakes.
// Keep the whole observation below the former 750ms collection interval.
pub(super) fn await_committed(runtime: &Runtime, filter: Value, expected: u64) -> Value {
    await_committed_read(
        || {
            runtime.request(&json!({
                "command":"activity_query", "committedOnly":true, "activityFilter":filter
            }))
        },
        expected,
    )
}

fn await_committed_read(mut read: impl FnMut() -> Result<Value, String>, expected: u64) -> Value {
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        let page = match read() {
            Ok(page) => Some(page),
            Err(error) if error.contains("SQLite busy; retry") => None,
            Err(error) => panic!("Committed activity read failed: {error}"),
        };
        assert!(
            std::time::Instant::now() < deadline,
            "Writer did not commit without a flush: {page:?}"
        );
        if let Some(page) = page {
            if page["activity"]["total"].as_u64() == Some(expected) {
                return page;
            }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
#[should_panic(expected = "Committed activity read failed: SQLite disk full.")]
fn committed_polling_does_not_retry_permanent_read_errors() {
    await_committed_read(|| Err("SQLite disk full.".into()), 0);
}

#[test]
#[should_panic(expected = "Writer did not commit without a flush")]
fn committed_polling_cannot_accept_a_success_after_its_deadline() {
    await_committed_read(
        || {
            std::thread::sleep(Duration::from_millis(510));
            Ok(json!({"activity":{"total":0}}))
        },
        0,
    );
}

#[test]
fn committed_polling_retries_busy_reads_with_metadata_and_writer_filters_without_flushing() {
    let directory = crate::test_directory();
    let runtime = Runtime::new(&directory.path().join("config.json"));
    runtime.flush().unwrap();
    for filter in [
        json!({"entityId":"profile"}),
        json!({"entityId":"profile","eventTypes":["profile_renamed"]}),
    ] {
        let query =
            json!({"command":"activity_query","committedOnly":true,"activityFilter":filter});
        let lock =
            osg_persistence::test_support::hold_exclusive(runtime.database.as_ref().unwrap())
                .unwrap();
        let busy = runtime.request(&query);
        assert!(busy.as_ref().unwrap_err().contains("SQLite busy; retry"));
        drop(lock);
        // Capture real contention before the separate 500ms wake budget.
        let mut first = Some(busy);
        let mut attempts = 0;
        let page = await_committed_read(
            || {
                attempts += 1;
                first.take().unwrap_or_else(|| runtime.request(&query))
            },
            0,
        );
        assert_eq!(attempts, 2);
        assert_eq!(page["activity"]["total"], 0);
    }
}
