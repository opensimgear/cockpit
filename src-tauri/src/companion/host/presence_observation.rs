use super::{roster_projection, Runtime};
use crate::observations;
use osg_companion_service::Hub;
use osg_streams::{NativeWake, TopicSpec};
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

const TOPIC: &str = "companion.presence";
pub(super) struct Observation {
    wake: Arc<NativeWake>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}
#[derive(Clone, Default)]
struct Projector {
    previous: Option<Value>,
    pairing: Value,
    revision: u64,
}
impl Projector {
    fn deliver(
        &mut self,
        material: Result<Option<(Value, Value, Vec<Value>)>, String>,
        pairing: Value,
        reviewable: bool,
        emit: &mut impl FnMut(Value) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.pairing != pairing {
            self.revision = self
                .revision
                .checked_add(1)
                .ok_or("Companion pairing revision exhausted.")?;
            self.pairing = pairing;
        }
        let next = match material {
            Ok(Some((host, firmware, usb))) => {
                roster_projection::public(host, firmware, &usb, reviewable, self.revision)
            }
            Ok(None) => Ok(roster_projection::empty(false, None, self.revision)),
            Err(_) => Err("Companion public roster is unavailable.".into()),
        }
        .unwrap_or_else(|error| roster_projection::empty(false, Some(&error), self.revision));
        if self.previous.as_ref() != Some(&next) {
            emit(next.clone())?;
            self.previous = Some(next);
        }
        Ok(())
    }
}
impl Runtime {
    pub(crate) fn observe_presence(
        self: &Arc<Self>,
        runtime: &observations::Runtime,
    ) -> Result<(), String> {
        let mut current = self
            .presence_observation
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let broker = runtime.broker();
        let publisher = broker
            .register(
                TopicSpec {
                    topic: TOPIC.into(),
                    source: "companion-host".into(),
                    audiences: vec!["ui".into(), "browser".into(), "mcp".into()],
                },
                roster_projection::empty(false, None, 0),
                runtime.captured_us(),
                TOPIC.into(),
            )
            .map_err(|e| e.to_string())?;
        let wake = Arc::new(NativeWake::default());
        if let Some(metadata) = self.metadata.get() {
            metadata.hub.observe_presence(wake.clone());
            metadata.hub.observe_record_changes(wake.clone());
        }
        let stop = Arc::new(AtomicBool::new(false));
        let (signal, cancelled, active) = (wake.clone(), stop.clone(), publisher.clone());
        let runtime = runtime.clone();
        let owner = Arc::downgrade(self);
        let worker_broker = broker.clone();
        let worker = thread::Builder::new()
            .name("companion-presence".into())
            .spawn(move || {
                let _ = signal.bind_thread(thread::current());
                let mut projector = Projector::default();
                signal.notify();
                while !cancelled.load(Ordering::Acquire) {
                    let observed = signal.observed();
                    let Some(owner) = owner.upgrade() else { break };
                    if owner.stopped.load(Ordering::Acquire) {
                        break;
                    }
                    let captured = owner.capture_presence(&mut projector, &mut |value| {
                        active
                            .publish_latest_state(
                                active.generation(),
                                value,
                                runtime.captured_us(),
                                TOPIC,
                            )
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    });
                    drop(owner);
                    let Ok(delay) = captured else { break };
                    signal.wait_scheduled(observed, delay);
                }
                worker_broker.retire(&active);
            })
            .map_err(|error| {
                broker.retire(&publisher);
                error.to_string()
            })?;
        let previous = current.replace(Observation {
            wake,
            stop,
            worker: Some(worker),
        });
        drop(current);
        drop(previous);
        Ok(())
    }
    fn capture_presence(
        &self,
        projector: &mut Projector,
        emit: &mut impl FnMut(Value) -> Result<(), String>,
    ) -> Result<Option<Duration>, String> {
        self.capture_prepared(projector, emit, || {})
    }
    fn capture_prepared(
        &self,
        projector: &mut Projector,
        emit: &mut impl FnMut(Value) -> Result<(), String>,
        before_commit: impl FnOnce(),
    ) -> Result<Option<Duration>, String> {
        // USB commits can enter Hub while retaining their state guard: preserve USB -> Hub order.
        let _init = self.metadata_init.lock().unwrap_or_else(|p| p.into_inner());
        let intent = self
            .pairing_intent
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (mut fingerprint, reviewable, offer, delay) = intent
            .as_ref()
            .map(|i| i.roster_signal())
            .unwrap_or((Value::Null, false, None, None));
        if self
            .roster_error
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_some()
        {
            projector.deliver(Err("Metadata unavailable".into()), fingerprint, false, emit)?;
            return Ok(delay);
        }
        if let Some(Err(_)) = self.services.get() {
            projector.deliver(Err("Service unavailable".into()), fingerprint, false, emit)?;
            return Ok(delay);
        }
        let Some(metadata) = self.metadata.get() else {
            let ready = self.retained_metadata_ready.load(Ordering::Acquire) || self.path.is_none();
            let material = ready.then(|| {
                (
                    json!({"clients":[],"pending":[],"instances":[]}),
                    json!({}),
                    vec![],
                )
            });
            projector.deliver(Ok(material), fingerprint, reviewable, emit)?;
            return Ok(delay);
        };
        let firmware = self
            .roster_firmware
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if !firmware.ready() {
            projector.deliver(Ok(None), fingerprint, false, emit)?;
            return Ok(delay);
        }
        let services_ready = self.services.get().is_some();
        let mut candidate_firmware = firmware.detached();
        let firmware_revision = firmware.revision;
        let snapshot = |devices: Vec<Value>| {
            metadata
                .hub
                .with_committed_presence(offer, |host, responder| (host, devices, responder))
        };
        let (raw_host, devices, responder) = match self.services.get() {
            Some(Ok(services)) => services.usb.with_committed_status(snapshot),
            _ => snapshot(vec![]),
        };
        if !fingerprint.is_null() {
            fingerprint["responder"] = responder.unwrap_or(Value::Null);
        }
        drop(firmware);
        drop(intent);
        drop(_init);
        // Reconcile and encode owned data without producer guards. Final compare
        // below prevents a completed intervening commit from publishing old rows.
        let mut host = raw_host.clone();
        let material = candidate_firmware
            .reconcile(&mut host, &devices)
            .map(|value| Some((host, value, devices.clone())));
        let mut prepared = None;
        let mut candidate_projector = projector.clone();
        candidate_projector.deliver(material, fingerprint.clone(), reviewable, &mut |value| {
            prepared = Some(value);
            Ok(())
        })?;
        before_commit();
        let listener = self.listener_gate.lock().unwrap_or_else(|p| p.into_inner());
        if self.stopped.load(Ordering::Acquire) {
            return Ok(delay);
        }
        let intent = self
            .pairing_intent
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let (mut current, _, offer, _) =
            intent
                .as_ref()
                .map(|i| i.roster_signal())
                .unwrap_or((Value::Null, false, None, None));
        let mut firmware = self
            .roster_firmware
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if firmware.revision != firmware_revision
            || self.services.get().is_some() != services_ready
            || matches!(self.services.get(), Some(Err(_)))
        {
            drop(firmware);
            drop(intent);
            self.wake_pairing_intent();
            return Ok(delay);
        }
        let mut commit = |latest_devices: Vec<Value>| {
            metadata
                .hub
                .with_committed_presence(offer, |latest_host, responder| {
                    if !current.is_null() {
                        current["responder"] = responder.unwrap_or(Value::Null);
                    }
                    if current != fingerprint
                        || latest_host != raw_host
                        || latest_devices != devices
                    {
                        return Ok::<bool, String>(false);
                    }
                    if let Some(next) = prepared.as_ref() {
                        emit(next.clone())?;
                    }
                    Ok(true)
                })
        };
        let committed = match self.services.get() {
            Some(Ok(services)) => services.usb.with_committed_status(commit),
            _ => commit(vec![]),
        }?;
        if committed {
            let changed = firmware.accept(candidate_firmware);
            *projector = candidate_projector;
            drop(intent);
            drop(listener);
            // The accepted version is serialized by the firmware owner, after
            // all producer guards are gone. New source commits wake the next pass.
            if changed && firmware.persist().is_err() {
                drop(firmware);
                self.wake_pairing_intent();
            }
        } else {
            drop(firmware);
            drop(intent);
            self.wake_pairing_intent();
        }
        Ok(delay)
    }
    pub(super) fn register_presence_wake(&self, hub: &Hub) {
        if let Some(observation) = self
            .presence_observation
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            hub.observe_presence(observation.wake.clone());
            hub.observe_record_changes(observation.wake.clone());
        }
    }
    pub(super) fn wake_pairing_intent(&self) {
        if let Some(observation) = self
            .presence_observation
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
        {
            observation.wake.notify();
        }
    }
}
impl Drop for Observation {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.wake.notify();
        if let Some(worker) = self.worker.take() {
            if worker.thread().id() != thread::current().id() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(test)]
mod tests;
