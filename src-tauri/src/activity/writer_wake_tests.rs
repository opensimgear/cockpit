use super::*;
use crate::profile_session::{RunOwner, State, Status};

// Read committed storage only: Flush would itself wake the writer and hide
// the defect these tests exercise. The old lifecycle path waits 750 ms.
fn await_committed(runtime: &Runtime, entity: &str, expected: u64) -> Value {
    await_committed_read(|| runtime.request(&json!({
        "command":"activity_query", "committedOnly":true,
        "activityFilter":{"entityId":entity}
    })), expected)
}

fn await_committed_read(mut read: impl FnMut() -> Result<Value,String>, expected: u64) -> Value {
    let deadline = std::time::Instant::now() + Duration::from_millis(500);
    loop {
        let page = match read() {
            Ok(page) => Some(page),
            Err(error) if error.contains("SQLite busy; retry") => None,
            Err(error) => panic!("Committed activity read failed: {error}"),
        };
        assert!(std::time::Instant::now() < deadline, "Writer did not commit without a flush: {page:?}");
        if let Some(page) = page {
            if page["activity"]["total"].as_u64() == Some(expected) { return page; }
        }
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn committed_polling_retries_a_busy_passive_read_without_flushing() {
    let directory = crate::test_directory();
    let runtime = Runtime::new(&directory.path().join("config.json"));
    runtime.flush().unwrap();
    let query=json!({"command":"activity_query","committedOnly":true});
    let lock=osg_persistence::test_support::hold_exclusive(runtime.database.as_ref().unwrap()).unwrap();
    let busy=runtime.request(&query);
    assert!(busy.as_ref().unwrap_err().contains("busy; retry"));
    drop(lock);
    // Capture a real read error before starting the wake oracle's 500ms budget;
    // the synthetic contention itself must not consume that separate deadline.
    let mut first=Some(busy);let mut attempts=0;
    let page=await_committed_read(||{
        attempts+=1;
        first.take().unwrap_or_else(||runtime.request(&query))
    },0);
    assert_eq!(attempts,2);
    assert_eq!(page["activity"]["total"],0);
}

#[test]
fn parked_writer_commits_brief_lifecycle_transitions_without_a_metadata_message() {
    let directory = crate::test_directory();
    let runtime = Runtime::new(&directory.path().join("config.json"));
    runtime.flush().unwrap();
    let observer = runtime.session_observer();
    let mut observer = observer.lock().unwrap();
    let mut status = Status { state:State::Stopped, owner:None, applied_snapshot:None,
        degradation:vec![], fault:None };
    observer.observe(&status);
    status.owner = Some(RunOwner { session:"lifecycle-wake".into(), generation:1,
        profile_id:"lifecycle-profile".into(), profile_revision:1, game_id:None });
    status.state = State::Running;
    observer.observe(&status);
    status.state = State::Degraded;
    status.degradation.push("Input unavailable".into());
    observer.observe(&status);
    status.state = State::Running;
    status.degradation.clear();
    observer.observe(&status);
    drop(observer);
    let events = await_committed(&runtime, "lifecycle-profile", 3);
    let mut kinds = events["activity"]["events"].as_array().unwrap().iter()
        .map(|event|event["eventType"].as_str().unwrap()).collect::<Vec<_>>();
    kinds.sort_unstable();
    assert_eq!(kinds, ["profile_session_activated", "profile_session_degraded", "profile_session_recovered"]);
}

#[test]
fn abandoning_an_action_commits_its_deferred_observation_without_another_message() {
    let directory = crate::test_directory();
    let runtime = Runtime::new(&directory.path().join("config.json"));
    let action = runtime.begin(&json!({"command":"profile_create","name":"Deferred"})).unwrap();
    let mut after = Snapshot::default();
    after.profile_value("deferred-profile", &json!({"id":"deferred-profile","name":"Deferred","revision":1}));
    let batch = observations::Batch::between(&Snapshot::default(), &after, std::time::Instant::now());
    assert!(runtime.registry.lock().unwrap().observe(batch).is_empty());
    runtime.flush().unwrap();
    drop(action);
    await_committed(&runtime, "deferred-profile", 1);
}
