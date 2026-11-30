use super::*;
use crate::rules::{Rule, TapEdge};

fn engine(rule: Rule) -> Phase {
    phase(unary(
        Operation::Builtin {
            rule,
            inputs: vec!["input".into()],
        },
        boolean_contract(),
        boolean_contract(),
    ))
}

#[test]
fn tap_edges_reach_the_sink_then_release_on_clock_advance() {
    for edge in [TapEdge::Press, TapEdge::Release] {
        let mut engine = engine(Rule::Tap { edge });
        feed(&mut engine, 1, 1, pressed(false));
        feed(&mut engine, 2, 10, pressed(true));
        assert_eq!(output(&engine), pressed(edge == TapEdge::Press));
        if edge == TapEdge::Release {
            engine.advance(Counter(40_000)).unwrap();
            assert_eq!(output(&engine), pressed(false));
            feed(&mut engine, 3, 40_001, pressed(false));
        }
        assert_eq!(output(&engine), pressed(true));
        let deadline = if edge == TapEdge::Press {
            30_010
        } else {
            70_001
        };
        engine.advance(Counter(deadline)).unwrap();
        assert_eq!(output(&engine), pressed(false));
        assert!(
            !engine.drain().is_empty(),
            "The route must deliver sink updates."
        );
    }
}

#[test]
fn repeat_advances_at_the_configured_rate_and_cancels_on_source_loss() {
    let mut engine = engine(Rule::Repeat { frequency_hz: 10.0 });
    feed(&mut engine, 1, 1, pressed(false));
    feed(&mut engine, 2, 10, pressed(true));
    assert_eq!(output(&engine), pressed(true));
    engine.advance(Counter(30_010)).unwrap();
    assert_eq!(output(&engine), pressed(false));
    engine.advance(Counter(100_010)).unwrap();
    assert_eq!(output(&engine), pressed(true));
    feed(&mut engine, 3, 100_020, SignalSample::Unavailable);
    assert_eq!(output(&engine), SignalSample::Unavailable);
    engine.advance(Counter(300_000)).unwrap();
    assert_eq!(output(&engine), SignalSample::Unavailable);
    feed(&mut engine, 4, 300_001, pressed(true));
    assert_eq!(output(&engine), pressed(false));
    feed(&mut engine, 5, 300_002, pressed(false));
    feed(&mut engine, 6, 300_003, pressed(true));
    assert_eq!(output(&engine), pressed(true));
}

#[test]
fn direct_connection_delivers_press_and_release_without_a_transform() {
    let contract = boolean_contract();
    let mut engine = phase(Program {
        sources: vec![source("source", "value", contract.clone())],
        nodes: vec![],
        sinks: vec![resource_sink("sink", endpoint("source", "value"), contract)],
        controllers: vec![],
    });
    feed(&mut engine, 1, 1, pressed(false));
    feed(&mut engine, 2, 2, pressed(true));
    assert!(engine.drain().iter().any(|effect| effect.sink_id == "sink" && effect.sample == pressed(true)));
    engine.advance(Counter(50_000)).unwrap();
    assert_eq!(engine.sample(&endpoint("source", "value")), Some(&pressed(true)));
    feed(&mut engine, 3, 50_001, pressed(false));
    assert!(engine.drain().iter().any(|effect| effect.sink_id == "sink" && effect.sample == pressed(false)));
}
