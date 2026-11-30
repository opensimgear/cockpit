use super::*;

fn apply(state: &mut State, rule: &Rule, down: bool, now: u64) -> bool {
    match state.apply(rule, &[Value::Button(down)], Kind::Button, now) {
        Some(Value::Button(value)) => value,
        value => panic!("Expected a boolean, received {value:?}"),
    }
}

#[test]
fn tap_fires_once_on_the_selected_edge_and_releases_on_its_timer() {
    for edge in [TapEdge::Press, TapEdge::Release] {
        let rule = Rule::Tap { edge };
        let mut state = State::default();
        // Neither a held baseline nor its release is a new authored press.
        assert!(!apply(&mut state, &rule, true, 0));
        assert!(!apply(&mut state, &rule, false, 1));
        assert_eq!(apply(&mut state, &rule, true, 10), edge == TapEdge::Press);
        let trigger = if edge == TapEdge::Press { 10 } else { 40_000 };
        if edge == TapEdge::Press {
            assert!(apply(&mut state, &rule, true, 30_009));
            assert!(!apply(&mut state, &rule, true, 30_010));
            assert!(!apply(&mut state, &rule, false, 40_000));
        } else {
            assert!(!apply(&mut state, &rule, true, 39_999));
            assert!(apply(&mut state, &rule, false, trigger));
            assert_eq!(state.next(), Some(trigger + 30_000));
            assert!(apply(&mut state, &rule, false, trigger + 29_999));
            assert!(!apply(&mut state, &rule, false, trigger + 30_000));
        }
        assert_eq!(state.next(), None);
        assert!(!apply(&mut state, &rule, false, 100_000));
    }
}

#[test]
fn repeat_has_configured_frequency_and_cancels_immediately_on_release() {
    for hz in [0.1, 7.5, 10.0, 60.0] {
        let rule = Rule::Repeat { frequency_hz: hz };
        let period = (1_000_000.0 / hz).round() as u64;
        let width = (period / 2).min(30_000);
        let mut state = State::default();
        assert!(!apply(&mut state, &rule, true, 0));
        assert_eq!(state.next(), None);
        assert!(!apply(&mut state, &rule, false, 1));
        assert!(apply(&mut state, &rule, true, 2));
        assert_eq!(state.next(), Some(2 + width));
        assert!(!apply(&mut state, &rule, true, 2 + width));
        assert_eq!(state.next(), Some(2 + period));
        assert!(apply(&mut state, &rule, true, 2 + period));
        assert!(!apply(&mut state, &rule, false, 3 + period));
        assert_eq!(state.next(), None);
        assert!(!apply(&mut state, &rule, false, 10 * period));
    }
}

#[test]
fn keyboard_transform_validation_and_serialization_are_strict() {
    let rules = [
        Rule::Tap {
            edge: TapEdge::Press,
        },
        Rule::Tap {
            edge: TapEdge::Release,
        },
        Rule::Repeat { frequency_hz: 12.5 },
    ];
    for rule in rules {
        assert_eq!(rule.validate(&[Kind::Button]).unwrap(), Kind::Button);
        assert!(rule.validate(&[]).is_err());
        assert!(rule.validate(&[Kind::Button, Kind::Button]).is_err());
        assert!(rule.validate(&[Kind::Hat]).is_err());
        let json = serde_json::to_value(&rule).unwrap();
        assert_eq!(serde_json::from_value::<Rule>(json).unwrap(), rule);
    }
    for frequency_hz in [0.0, -1.0, 0.09, 60.1, f64::NAN, f64::INFINITY] {
        assert!(Rule::Repeat { frequency_hz }
            .validate(&[Kind::Button])
            .is_err());
    }
    assert!(serde_json::from_str::<Rule>(r#"{"kind":"tap","edge":"change"}"#).is_err());
    assert!(serde_json::from_str::<Rule>(r#"{"kind":"hold"}"#).is_err());
}

#[test]
fn two_instances_of_the_same_transform_keep_independent_timing() {
    let mut first = State::default();
    let mut second = State::default();
    let slow = Rule::Repeat { frequency_hz: 5.0 };
    let fast = Rule::Repeat { frequency_hz: 20.0 };
    for (state, rule) in [(&mut first, &slow), (&mut second, &fast)] {
        assert!(!apply(state, rule, false, 0));
        assert!(apply(state, rule, true, 1));
        assert!(!apply(state, rule, true, 30_001));
    }
    assert_eq!(first.next(), Some(200_001));
    assert_eq!(second.next(), Some(50_001));
    assert!(!apply(&mut first, &slow, true, 50_001));
    assert!(apply(&mut second, &fast, true, 50_001));
}
