//! Exercise source retirement at the typed ingress, through the desktop
//! scheduler, coordinator and worker. The adapter only records events.
use super::*;
use osg_mapping::desktop::MouseButton;

struct Routes {
    desktop: Desktop,
    phase: Phase,
    events: Arc<Mutex<Vec<NativeEvent>>>,
}

impl Routes {
    fn new(controller: Action, companion: Action) -> Self {
        let mut program = source_program(controller, false);
        let panel = endpoint("companion", "button");
        program.sources.push(SourcePort {
            endpoint: panel.clone(),
            contract: contract(),
        });
        program.sinks.push(Sink {
            id: "panel".into(),
            endpoint: endpoint("desktop", "panel"),
            from: panel,
            contract: companion.contract(),
            kind: SinkKind::Desktop { action: companion },
        });
        let (desktop, phase, _, events) = prepared_program_fixture(program);
        let mut routes = Self { desktop, phase, events };
        routes.submit("source", 7, 1, Reason::Baseline, false);
        routes.submit("companion", 12, 1, Reason::Baseline, false);
        routes.desktop.start_focused(&routes.phase, true).unwrap();
        routes
    }

    fn submit(&mut self, source: &str, generation: u64, sequence: u64, reason: Reason, down: bool) {
        let captured_us = Counter(self.phase.at_us().0 + 1);
        let frame = Frame {
            source: source.into(),
            generation: Counter(generation),
            sequence: Counter(sequence),
            captured_us,
            reason,
            changes: if matches!(reason, Reason::Disconnect | Reason::Gap) {
                vec![]
            } else {
                vec![Change { port_id: "button".into(), sample: boolean(down) }]
            },
        };
        self.phase.accept(frame.clone(), captured_us).unwrap();
        self.phase.drain();
        self.desktop.poll_focused(&[frame], &self.phase, true).unwrap();
    }

    fn take(&self) -> Vec<NativeEvent> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }

    fn stop(&mut self) {
        self.desktop.stop().unwrap();
        let state = self.desktop.output.snapshot();
        assert!(state.held.is_empty() && state.possible_held.is_empty());
        assert!(state.runs.is_empty() && state.owners.is_empty());
        assert!(state.cleanup_complete && !state.uncertain);
    }
}

fn key(usage: u16, down: bool) -> NativeEvent {
    NativeEvent::Key { usage, down, repeat: false }
}

#[test]
fn disconnect_only_releases_the_lost_chord_and_replug_requires_neutral() {
    let chord = |usage| Action::Chord { keys: vec![Key(224), Key(usage)] };
    let mut routes = Routes::new(chord(10), chord(9));
    routes.submit("source", 7, 2, Reason::Change, true);
    routes.submit("companion", 12, 2, Reason::Change, true);
    assert_eq!(routes.take(), [key(224, true), key(10, true), key(9, true)]);
    routes.submit("source", 7, 3, Reason::Disconnect, false);
    assert_eq!(routes.take(), [key(10, false)]);
    routes.submit("source", 8, 1, Reason::Baseline, true);
    routes.submit("source", 8, 2, Reason::Change, true);
    assert!(routes.take().is_empty());
    routes.submit("companion", 12, 3, Reason::Change, false);
    assert_eq!(routes.take(), [key(9, false), key(224, false)]);
    routes.submit("source", 8, 3, Reason::Change, false);
    routes.submit("source", 8, 4, Reason::Change, true);
    assert_eq!(routes.take(), [key(224, true), key(10, true)]);
    routes.stop();
    assert_eq!(routes.take(), [key(10, false), key(224, false)]);
}

#[test]
fn replaced_companion_cannot_inherit_a_shared_drag_or_release_its_peer() {
    let hold = Action::MouseHold { button: MouseButton::Left };
    let mouse = |down| NativeEvent::MouseButton { button: MouseButton::Left, down };
    let mut routes = Routes::new(hold.clone(), hold);
    routes.submit("companion", 12, 2, Reason::Change, true);
    routes.submit("source", 7, 2, Reason::Change, true);
    assert_eq!(routes.take(), [mouse(true)]);
    // A replacement may deliver its first snapshot before a separate
    // disconnect indication. The old generation's contribution must retire.
    routes.submit("companion", 13, 1, Reason::Baseline, true);
    assert!(routes.take().is_empty());
    routes.submit("source", 7, 3, Reason::Disconnect, false);
    assert_eq!(routes.take(), [mouse(false)]);
    routes.submit("companion", 13, 2, Reason::Change, false);
    routes.submit("companion", 13, 3, Reason::Change, true);
    assert_eq!(routes.take(), [mouse(true)]);
    routes.submit("companion", 13, 4, Reason::Gap, false);
    assert_eq!(routes.take(), [mouse(false)]);
    routes.stop();
    assert!(routes.take().is_empty());
}
