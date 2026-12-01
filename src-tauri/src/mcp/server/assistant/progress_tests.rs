use super::*;
use crate::gateways::GatewayManager;
use serde_json::Value;
use std::sync::mpsc;

fn fixture() -> (Reporter, mpsc::Receiver<Value>) {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_fixture_assistant(request).unwrap();
    let (send, receive) = mpsc::channel();
    let channel = tauri::ipc::Channel::new(move |body| {
        send.send(body.deserialize::<Value>()?).unwrap();
        Ok(())
    });
    (
        Reporter::new(server, run, request, Some(ProgressSink::Desktop(channel))),
        receive,
    )
}

#[test]
fn progress_is_ordered_cumulative_and_resets_each_round() {
    let (mut reporter, receive) = fixture();
    reporter.round_started().unwrap();
    reporter.text("first", false).unwrap();
    reporter.text("first complete", true).unwrap();
    reporter.tool_started("profile_status", None).unwrap();
    reporter
        .tool_finished("profile_status", "completed", None)
        .unwrap();
    reporter.round_started().unwrap();
    reporter.text("next", false).unwrap();
    let events: Vec<_> = receive.try_iter().collect();
    assert_eq!(events.len(), 7);
    assert_eq!(events[0]["kind"], "round-started");
    assert_eq!(events[1]["text"], "first");
    assert_eq!(events[2]["text"], "first complete");
    assert_eq!(events[3]["kind"], "tool-started");
    assert_eq!(events[4]["state"], "completed");
    assert_eq!(events[6]["text"], "next");
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["sequence"], index + 1);
        assert_eq!(event["requestId"], reporter.request.to_string());
        assert!(event.get("operationId").is_none());
    }
    reporter.server.shutdown();
}

#[test]
fn retirement_fences_stop_and_provider_replacement() {
    let (mut reporter, receive) = fixture();
    reporter.text("before", false).unwrap();
    reporter.delivery.lock().unwrap().last_sent = Some(Instant::now() + Duration::from_secs(1));
    reporter.text("before retirement", false).unwrap();
    assert!(reporter.server.cancel_assistant(reporter.request));
    assert_eq!(reporter.flush_text().unwrap_err(), STOPPED);
    assert_eq!(reporter.text("after", true).unwrap_err(), STOPPED);
    assert!(reporter
        .tool_finished("profile_status", "completed", None)
        .is_err());
    assert_eq!(receive.try_iter().count(), 1);
    reporter.server.shutdown();

    let (mut reporter, receive) = fixture();
    reporter
        .server
        .start_assistant_run(super::super::RunProvider::Embedded, 1)
        .unwrap();
    assert!(reporter.round_started().is_err());
    assert!(receive.try_iter().next().is_none());
    reporter.server.shutdown();
}

#[test]
fn flush_delivers_only_the_latest_throttled_text_in_the_current_round() {
    let (mut reporter, receive) = fixture();
    reporter.text("one", false).unwrap();
    reporter.delivery.lock().unwrap().last_sent = Some(Instant::now() + Duration::from_secs(1));
    reporter.text("one two", false).unwrap();
    reporter.text("one two three", false).unwrap();
    assert_eq!(receive.try_recv().unwrap()["text"], "one");
    assert!(receive.try_recv().is_err());
    reporter.flush_text().unwrap();
    reporter.flush_text().unwrap();
    assert_eq!(receive.try_recv().unwrap()["text"], "one two three");
    assert!(receive.try_recv().is_err());

    reporter.delivery.lock().unwrap().last_sent = Some(Instant::now() + Duration::from_secs(1));
    reporter.text("one two three four", false).unwrap();
    reporter.round_started().unwrap();
    reporter.flush_text().unwrap();
    assert_eq!(receive.try_recv().unwrap()["kind"], "round-started");
    assert!(receive.try_recv().is_err());
    reporter.server.shutdown();
}

#[test]
fn coalesces_text_bounds_utf8_events_and_bytes_and_keeps_tools() {
    let (mut reporter, receive) = fixture();
    reporter.text("a", false).unwrap();
    reporter.text("ab", false).unwrap();
    reporter.text("abc", true).unwrap();
    assert_eq!(receive.try_iter().count(), 2);
    let large = "🛞".repeat(MAX_TEXT_BYTES);
    reporter.text(&large, true).unwrap();
    let text = receive.recv().unwrap();
    assert_eq!(text["text"].as_str().unwrap().len(), MAX_TEXT_BYTES);
    for index in 0..200 {
        reporter.round_started().unwrap();
        reporter.text(&format!("{index}{large}"), true).unwrap();
    }
    reporter.tool_started("profile_status", None).unwrap();
    reporter
        .tool_finished("profile_status", "completed", None)
        .unwrap();
    let events: Vec<_> = receive.try_iter().collect();
    assert_eq!(events.last().unwrap()["kind"], "tool-finished");
    assert!(reporter.delivery.lock().unwrap().text_bytes <= MAX_TEXT_BUDGET);
    for _ in 0..MAX_EVENTS {
        reporter.tool_started("profile_status", None).unwrap();
    }
    let delivery = reporter.delivery.lock().unwrap();
    assert_eq!(delivery.sequence, MAX_EVENTS);
    assert!(delivery.bytes <= MAX_BYTES);
    drop(delivery);
    reporter.server.shutdown();
}

#[test]
fn optional_or_disconnected_delivery_preserves_native_authority() {
    let (mut reporter, _) = fixture();
    reporter.delivery.lock().unwrap().channel = None;
    reporter.text("no renderer", true).unwrap();
    assert!(reporter.server.check_provider_run(&reporter.run).is_ok());
    reporter.delivery.lock().unwrap().channel = Some(tauri::ipc::Channel::new(|_| {
        Err(tauri::Error::AssetNotFound("renderer disconnected".into()))
    }));
    reporter.tool_started("profile_status", None).unwrap();
    assert!(reporter.delivery.lock().unwrap().channel.is_none());
    reporter
        .tool_finished("profile_status", "completed", None)
        .unwrap();
    assert!(reporter.server.check_provider_run(&reporter.run).is_ok());
    reporter.server.shutdown();
}

#[test]
fn mcp_retains_bounded_cursor_pages_and_stop_fences_late_progress() {
    let server = Server::open(Arc::new(GatewayManager::mcp_test_manager()), None);
    let request = Uuid::new_v4();
    let run = server.begin_fixture_assistant(request).unwrap();
    let log = Arc::new(Mutex::new(ProgressLog::default()));
    let mut reporter = Reporter::new(
        server.clone(),
        run,
        request,
        Some(ProgressSink::Mcp(log.clone())),
    );
    let page = |after| log.lock().unwrap().page(after);
    assert_eq!(page(0)["firstAvailableSequence"], Value::Null);
    for _ in 0..6 {
        reporter.tool_started("profiles_list", None).unwrap();
    }
    assert_eq!(page(0)["nextSequence"], 4);
    assert_eq!(page(0)["hasMore"], true);
    assert_eq!(page(4)["events"][0]["sequence"], 5);
    assert_eq!(page(4)["nextSequence"], 6);
    assert_eq!(page(4)["hasMore"], false);
    assert_eq!(page(99)["nextSequence"], 6);

    let escaped_text = "\0".repeat(MAX_TEXT_BYTES);
    for index in 0..10 {
        reporter
            .text(&format!("{index}{escaped_text}"), true)
            .unwrap();
    }
    let retained = page(0);
    assert_eq!(retained["gap"], true);
    assert_eq!(retained["truncated"], true);
    assert_eq!(
        retained["events"][0]["sequence"],
        retained["firstAvailableSequence"]
    );
    assert_eq!(
        retained["events"][0]["text"].as_str().unwrap().len(),
        MAX_TEXT_BYTES
    );
    assert!(log.lock().unwrap().bytes <= RETAINED_BYTES);

    assert!(server.cancel_assistant(request));
    assert_eq!(reporter.text("late", true).unwrap_err(), STOPPED);
    assert_eq!(page(0), retained);
    server.shutdown();
}
