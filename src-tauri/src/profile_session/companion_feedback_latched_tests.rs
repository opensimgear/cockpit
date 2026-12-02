use super::*;
use osg_mapping::{program::{Comparison, InputBinding, Node, Operation},
    signal::ScalarSchema, engine::typed::native::{NativeFrame, NativeCapture, NativeLease,
        NativeChange, NativeChangeKind, NativeContributor, NativeInput, NativeValidity,
        NativeSourceRegistration, NativePortRegistration, NativePolicy}};

fn native_frame(sequence: u64, now: u64, baseline: bool) -> NativeFrame {
    NativeFrame {
        source: "dcs".into(), generation: Counter(1), sequence: Counter(sequence), clock_id: "clock".into(),
        captures: vec![NativeCapture { producer_id: "bios".into(), generation: Counter(1),
            sequence: Counter(sequence), byte_offset: None, captured_us: Counter(now) }],
        leases: vec![NativeLease { domain_id: "bios".into(), generation: Counter(1),
            observation: 0, valid_until_us: Counter(now + 1_000_000) }],
        changes: if baseline { vec![NativeChange { port_id: "altitude".into(), continuity: Counter(1),
            kind: NativeChangeKind::Baseline, sample: SignalSample::scalar(PortValue::Number(159.7)),
            contributors: vec![NativeContributor { input: NativeInput::Channel("altitude".into()),
                capture: 0, validity: NativeValidity::Latched { lease: 0 } }] }] } else { vec![] },
    }
}

#[test]
fn steady_numeric_threshold_feedback_renews_from_native_lease_and_expires_on_loss() {
    let mut fixture = Fixture::new();
    fixture.plan.sources.clear();
    let source = Endpoint { node_id: "dcs".into(), port_id: "altitude".into() };
    let indicator = Endpoint { node_id: "threshold".into(), port_id: "state".into() };
    let numeric = PortContract::State { schema: ScalarSchema::Number { min: 0.0, max: 10000.0,
        unit: None }, freshness_ms: 1000, fallback: None };
    fixture.plan.program.sources = vec![SourcePort { endpoint: source.clone(), contract: numeric.clone() }];
    fixture.plan.program.sinks[0].from = indicator.clone();
    fixture.plan.program.nodes = vec![Node { id: indicator.node_id.clone(),
        inputs: vec![InputBinding { port_id: "input".into(), from: source.clone(),
            contract: numeric, edge_id: "altitude-threshold".into() }],
        outputs: vec![PortDescriptor { id: indicator.port_id.clone(), name: "State".into(),
            direction: Direction::Output, contract: fixture.plan.sinks[0].contract.clone() }],
        operation: Operation::Hysteresis { press: 100.0, release: 90.0, comparison: Comparison::GreaterEqual } }];
    let mut adapter = fixture.prepared();
    fixture.acquire(&mut adapter, &[]);
    let open = fixture.connect();
    adapter.bind_delivery_plan(&fixture.delivery()).unwrap();
    assert!(adapter.baseline(&fixture.hub, |_| Ok(()), 100).unwrap().unwrap().is_empty());
    let mut phase = Phase::new(fixture.plan.program.clone(), Counter(1), uuid::Uuid::new_v4().to_string()).unwrap();
    phase.pin_native_clock("clock").unwrap();
    phase.register_native_source(NativeSourceRegistration { source: "dcs".into(), clock_id: "clock".into(),
        ports: vec![NativePortRegistration { port_id: "altitude".into(), family: "bios".into(), policy: NativePolicy::Latched }] }).unwrap();
    phase.accept_admissions([native_frame(1, 100, true).into()], Counter(100)).unwrap();
    phase.drain();
    adapter.arm(phase.run_token()).unwrap();
    publish(&mut adapter, &fixture, &phase);
    complete_at(&mut adapter, &fixture, &phase);
    let initial = wire(&fixture.hub, fixture.frame(&open, "heartbeat", "1"));
    assert_eq!(initial["feedback"]["values"][0]["value"], true);
    let revision = phase.sample_revision();

    for sequence in 2..=4 {
        let now = 100 + (sequence - 1) * 800_000;
        fixture.clock.store(now, Ordering::Release);
        wire(&fixture.hub, fixture.frame(&open, "heartbeat", &(sequence * 2).to_string()));
        phase.accept_admissions([native_frame(sequence, now, false).into()], Counter(now)).unwrap();
        let current = phase.inspected_observation(&indicator).unwrap();
        assert_eq!(current.sample, &SignalSample::scalar(PortValue::Boolean(true)));
        assert_eq!(current.captured_at, Some(Counter(100)));
        assert_eq!(current.observed_at, Some(Counter(100)));
        assert_eq!(current.freshness_at, Some(Counter(now)));
        assert_eq!(phase.sample_revision(), revision);
        assert!(phase.drain().is_empty());
        std::thread::sleep(Duration::from_millis(760));
        publish(&mut adapter, &fixture, &phase);
        complete_at(&mut adapter, &fixture, &phase);
        let feedback = wire(&fixture.hub, fixture.frame(&open, "heartbeat", &(sequence * 2 + 1).to_string()));
        assert_eq!(feedback["feedback"]["values"][0]["status"], "fresh");
        assert_eq!(feedback["feedback"]["values"][0]["value"], true);
        assert!(feedback["feedback"]["values"][0]["sourceAgeMs"].as_u64().unwrap() < 1000);
    }
    let expired = 3_400_100;
    phase.advance(Counter(expired)).unwrap();
    cooldown();
    publish(&mut adapter, &fixture, &phase);
    complete_at(&mut adapter, &fixture, &phase);
    let feedback = wire(&fixture.hub, fixture.frame(&open, "heartbeat", "10"));
    assert_eq!(feedback["feedback"]["values"][0]["status"], "stale");
    assert!(feedback["feedback"]["values"][0]["value"].is_null());
}
