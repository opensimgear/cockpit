use super::*;
use crate::tests::fixture;

fn shared() -> Shared {
    Shared {
        state: Mutex::new(State {
            slots: BTreeMap::new(),
            pending: VecDeque::new(),
            recovery: BTreeMap::new(),
            recovery_order: VecDeque::new(),
            recovery_turn: true,
            pending_bytes: 0,
            next: 0,
            stop: false,
        }),
        wake: Condvar::new(),
    }
}
fn source() -> Source {
    let mut registry = Registry::default();
    let id = registry.connect(fixture("typed-queue", None)).unwrap();
    registry.sources.remove(&id).unwrap()
}

#[test]
fn native_reports_reuse_immutable_descriptor_and_replace_it_at_generation_boundary() {
    let shared = shared();
    let mut source = source();
    let broker = Broker::new("descriptor-sharing".into()).unwrap();
    let slot = shared
        .prepare(&broker, &source.saved.id, "session", &source, 1)
        .unwrap();
    let initial = shared.next().unwrap().update.source.unwrap();
    source.sequence = 1;
    shared.capture(&source.saved.id, "change", |slot| {
        Update::new(
            &source.saved.id,
            "session",
            Some(&source),
            "change",
            2,
            false,
            slot,
        )
    });
    let report = shared.next().unwrap().update.source.unwrap();
    assert!(Arc::ptr_eq(&initial.controls, &report.controls));
    source.generation += 1;
    source.controls[1].max = 100;
    shared.capture(&source.saved.id, "metadata", |slot| {
        Update::new(
            &source.saved.id,
            "session",
            Some(&source),
            "metadata",
            3,
            false,
            slot,
        )
    });
    let replacement = shared.next().unwrap().update.source.unwrap();
    assert!(!Arc::ptr_eq(&report.controls, &replacement.controls));
    assert_eq!(report.controls[1].max, 32767);
    assert_eq!(replacement.controls[1].max, 100);
    slot.unpin();
}

fn capture(queue: &Shared, source: &Source, epoch: u64) {
    queue.capture(&source.saved.id, "change", |slot| {
        Update::new(
            &source.saved.id,
            "session",
            Some(source),
            "change",
            epoch,
            false,
            slot,
        )
    });
}

#[test]
fn recovery_and_fifo_sources_get_fair_service_under_repeated_overflow() {
    let queue = shared();
    let broker = Broker::new("fair-recovery".into()).unwrap();
    let sources = [source(), source(), source()];
    let mut slots = Vec::new();
    for source in &sources {
        slots.push(
            queue
                .prepare(&broker, &source.saved.id, "session", source, 1)
                .unwrap(),
        );
        queue.next().unwrap();
    }
    let flood = |source: &Source, start: u64| {
        let last = start + MAX_PENDING as u64;
        for epoch in start..=last {
            capture(&queue, source, epoch);
        }
        last
    };
    let receive = |source: &Source, epoch, resync| {
        let work = queue.next().unwrap();
        assert_eq!(work.update.id, source.saved.id);
        assert_eq!(work.update.epoch, epoch);
        assert_eq!(work.resync, resync);
    };

    let first = flood(&sources[0], 2);
    let second = flood(&sources[1], 2);
    capture(&queue, &sources[2], 2);
    receive(&sources[0], first, true);
    // A new overflow must not starve the unrelated ordered report or older recovery.
    let repeated = flood(&sources[0], first + 1);
    receive(&sources[2], 2, false);
    receive(&sources[1], second, true);
    receive(&sources[0], repeated, true);
    for slot in slots {
        slot.unpin();
    }
}

#[test]
fn repeated_overflow_publishes_the_latest_snapshot_then_resumes_ordered_input() {
    use super::super::test_support::{block_publication, wait_processed};
    use super::super::tests::{baseline, setup};

    let (mut registry, _broker, id, mut reader) = setup();
    reader.recv().unwrap();
    baseline(&mut registry, &id);
    reader.recv().unwrap();
    reader.recv().unwrap();
    for start in [1, 1000] {
        let gate = block_publication(&id);
        registry
            .report(&id, 1, &BTreeMap::from([(1, start)]))
            .unwrap();
        gate.entered();
        let latest = start + 500;
        for value in (start + 1)..=latest {
            registry
                .report(&id, 1, &BTreeMap::from([(1, value)]))
                .unwrap();
        }
        gate.release();
        wait_processed(&registry, &id);
        let loss = reader.try_recv().unwrap().expect("overflow loss");
        assert_eq!(loss.kind, "loss");
        assert_eq!(loss.reason.as_deref(), Some("baseline-reset"));
        let restored = reader.try_recv().unwrap().expect("fresh baseline");
        assert_eq!(restored.kind, "snapshot");
        assert_eq!(
            restored.payload.unwrap()["controls"][1]["value"]["native"],
            latest
        );
        assert!(reader.try_recv().unwrap().is_none());

        // Deliver distinct subsequent values without replaying covered reports or another loss.
        for value in [latest + 1, latest + 2] {
            registry
                .report(&id, 1, &BTreeMap::from([(1, value)]))
                .unwrap();
            wait_processed(&registry, &id);
            let frame = reader.try_recv().unwrap().expect("post-recovery report");
            assert_eq!(frame.kind, "snapshot");
            assert_eq!(
                frame.payload.unwrap()["controls"][1]["value"]["native"],
                value
            );
            assert!(reader.try_recv().unwrap().is_none());
        }
    }
}

#[test]
fn stalled_consumer_respects_pending_and_per_source_recovery_budgets() {
    let queue = shared();
    let source = source();
    let broker = Broker::new("queue-bound".into()).unwrap();
    let slot = queue
        .prepare(&broker, &source.saved.id, "session", &source, 1)
        .unwrap();
    queue.next().unwrap();
    for epoch in 2..1000 {
        capture(&queue, &source, epoch);
        let state = queue.state.lock().unwrap();
        assert!(state.pending.len() <= MAX_PENDING);
        assert!(state.pending_bytes <= MAX_PENDING_BYTES);
        assert!(state.recovery.len() <= 1);
        assert!(state.recovery_order.len() <= 1);
    }
    slot.unpin();
}

#[test]
fn unresolved_retirement_never_replaces_an_active_slot() {
    let shared = shared();
    let source = source();
    let broker = Broker::new("retirement-race".into()).unwrap();
    let slot = shared
        .prepare(&broker, &source.saved.id, "session", &source, 1)
        .unwrap();
    shared.next().unwrap();
    slot.unpin();
    assert!(slot.begin_retire());
    assert!(shared
        .prepare(&broker, &source.saved.id, "session", &source, 2)
        .is_err());
    assert!(Arc::ptr_eq(
        &shared.state.lock().unwrap().slots[&source.saved.id],
        &slot
    ));
    slot.cancel_retire();
    let following = shared
        .prepare(&broker, &source.saved.id, "session", &source, 3)
        .unwrap();
    assert!(Arc::ptr_eq(&slot, &following));
    following.unpin();
}
