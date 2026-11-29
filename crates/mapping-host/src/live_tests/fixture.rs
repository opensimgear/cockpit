use super::*;
use osg_mapping::profile::Profile;
use osg_virtual_controller::{
    feeder::{Feeder, Message},
    session::{Channel, Factory},
    vjoy::{Axis, Binding, Driver, Position, Slot, Status},
};
use std::time::Instant;
#[derive(Default)]
struct State {
    calls: Vec<String>,
    dead: bool,
    busy: bool,
    blocked_recovery: bool,
    failed_stop: bool,
    expire_stop_once: bool,
    now_us: u64,
    cadence_clock: Option<Instant>,
    renewals: Vec<u64>,
    stop_failures: Vec<String>,
    spawns: usize,
}
struct Backend {
    shared: Arc<Mutex<State>>,
    bindings: Vec<Binding>,
}
impl Driver for Backend {
    fn check(&mut self) -> Result<(), String> {
        Ok(())
    }
    fn inspect(&mut self, id: u8) -> Result<Slot, String> {
        let b = self
            .bindings
            .iter()
            .find(|b| b.slot == id)
            .ok_or("Missing slot")?;
        Ok(Slot {
            id,
            status: if self.shared.lock().unwrap().busy {
                Status::Busy
            } else {
                Status::Free
            },
            owner_pid: None,
            buttons: b.layout.buttons,
            axes: b
                .axes
                .iter()
                .map(|u| Axis {
                    usage: *u,
                    min: 0,
                    max: 32767,
                })
                .collect(),
            continuous_hats: b.layout.hats,
            discrete_hats: 0,
            force_feedback: false,
        })
    }
    fn acquire(&mut self, id: u8) -> Result<(), String> {
        self.shared
            .lock()
            .unwrap()
            .calls
            .push(format!("acquire:{id}"));
        Ok(())
    }
    fn submit(&mut self, id: u8, p: &Position) -> Result<(), String> {
        self.shared
            .lock()
            .unwrap()
            .calls
            .push(format!("submit:{id}:{}", p.words[18]));
        Ok(())
    }
    fn release(&mut self, id: u8) {
        self.shared
            .lock()
            .unwrap()
            .calls
            .push(format!("release:{id}"));
    }
}
struct Child {
    feeder: Feeder<Backend>,
    shared: Arc<Mutex<State>>,
    terminated: bool,
}
impl Channel for Child {
    fn request(&mut self, request: &Message) -> Result<(), String> {
        if matches!(request, Message::Recover { .. })
            && self.shared.lock().unwrap().blocked_recovery
        {
            return Err("External owner prevents recovery".into());
        }
        let stopping = matches!(request, Message::Stop { .. });
        // This host boundary is a deterministic feeder fixture, not a second
        // OS scheduler/deadline qualification. Only the dedicated idle renewal
        // cadence check opts into independently progressing time after setup.
        let now = {
            let mut state = self.shared.lock().unwrap();
            if stopping && std::mem::take(&mut state.expire_stop_once) {
                state.now_us += osg_virtual_controller::feeder::LEASE_US + 1;
            }
            state.now_us
                + state
                    .cadence_clock
                    .map_or(0, |clock| clock.elapsed().as_micros() as u64)
        };
        let result = if stopping && self.shared.lock().unwrap().failed_stop {
            Err("Stop acknowledgement lost".into())
        } else {
            self.feeder.receive(request.clone(), now)
        };
        if result.is_ok() && matches!(request, Message::Renew { .. }) {
            self.shared.lock().unwrap().renewals.push(now);
        }
        if stopping {
            if let Err(error) = &result {
                self.shared
                    .lock()
                    .unwrap()
                    .stop_failures
                    .push(error.clone());
            }
        }
        result
    }
    fn alive(&mut self) -> bool {
        !self.terminated && !self.shared.lock().unwrap().dead
    }
    fn terminate(&mut self) {
        self.terminated = true;
        self.feeder.stop();
    }
}
fn setup() -> (
    Service,
    tempfile::TempDir,
    Profile,
    Vec<Assignment>,
    Arc<Mutex<State>>,
) {
    let (old, root, profile, assignments, _) = super::tests::setup();
    old.shutdown();
    drop(old);
    Store::new(root.path().into())
        .save_assignments(&profile.id, &assignments)
        .unwrap();
    let bindings: Vec<_> = profile
        .targets
        .iter()
        .enumerate()
        .map(|(i, t)| Binding {
            target: t.id.clone(),
            slot: i as u8 + 1,
            axes: (0..t.layout.axes.len()).map(|n| 0x30 + n as u32).collect(),
            layout: t.layout.clone(),
        })
        .collect();
    let state = Arc::new(Mutex::new(State {
        now_us: 1,
        ..State::default()
    }));
    let child_state = state.clone();
    let child_bindings = bindings.clone();
    let factory: Factory = Arc::new(move || {
        child_state.lock().unwrap().spawns += 1;
        Ok(Box::new(Child {
            feeder: Feeder::new(Backend {
                shared: child_state.clone(),
                bindings: child_bindings.clone(),
            }),
            shared: child_state.clone(),
            terminated: false,
        }))
    });
    let service = Service::with_output(
        Arc::new(ControllerService::new(None, false)),
        Some(root.path().into()),
        Arc::new(|| Ok(vec![])),
        factory,
        true,
    );
    service
        .request(
            &json!({"command":"mapping_targets_save","profileId":profile.id,"bindings":bindings}),
        )
        .unwrap();
    (service, root, profile, assignments, state)
}
fn wait_for(service: &Service, predicate: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let status = service
            .request(&json!({"command":"mapping_status"}))
            .unwrap();
        if predicate(&status) {
            return status;
        }
        assert!(Instant::now() < deadline, "Status: {status}");
        std::thread::sleep(Duration::from_millis(5));
    }
}
