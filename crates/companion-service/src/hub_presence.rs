use super::Hub;
use osg_streams::NativeWake;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex, Weak};

const MAX_OBSERVERS: usize = 64;

#[derive(Clone, Default)]
pub(super) struct Signal(Arc<Mutex<Vec<Weak<NativeWake>>>>);

impl Signal {
    pub(super) fn observe(&self, wake: Arc<NativeWake>) {
        let mut watchers = self.0.lock().unwrap_or_else(|p| p.into_inner());
        watchers.retain(|watch| watch.strong_count() > 0);
        let weak = Arc::downgrade(&wake);
        if watchers.len() < MAX_OBSERVERS && !watchers.iter().any(|old| old.ptr_eq(&weak)) {
            watchers.push(weak);
            wake.notify();
        }
    }

    pub(super) fn notify(&self) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .retain(|watch| {
                if let Some(wake) = watch.upgrade() {
                    wake.notify();
                    true
                } else {
                    false
                }
            });
    }
}

impl Hub {
    /// Read committed display metadata without expiry, persistence, I/O or input
    /// collection. The callback remains ordered against every Hub mutation.
    pub fn with_committed_presence<R>(
        &self,
        offer: Option<&str>,
        publish: impl FnOnce(Value, Option<Value>) -> R,
    ) -> R {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let clients = inner.record.credentials.iter().map(|client| {
            let transports = inner.sessions.values().filter(|session| session.companion_id == client.companion_id)
                .map(|session| session.transport).collect::<std::collections::BTreeSet<_>>();
            let (profile, error) = match Self::connection_render_profile(&inner, &client.companion_id) {
                Ok(profile) => (profile, None), Err(error) => (None, Some(error)),
            };
            json!({"companionId":client.companion_id,"name":client.name,"kind":client.kind,
                "connected":inner.connections.values().any(|id| id == &client.companion_id),
                "sessionConnected":inner.connections.values().any(|id| id == &client.companion_id),
                "transports":transports,"renderProfile":profile,"renderProfileError":error,
                "displayReports":super::display::client_reports(&inner,&client.companion_id),
                "operation":inner.sessions.values().filter(|s|s.companion_id==client.companion_id).find_map(|s|s.operation.as_ref()),
                "panelError":inner.sessions.values().filter(|s|s.companion_id==client.companion_id&&s.panel_error)
                    .map(|s|s.operation.as_ref().and_then(|o|o["message"].as_str()).unwrap_or("The screen cannot display the assigned panel.")).next()})
        }).collect::<Vec<_>>();
        let instances = inner.record.instances.iter().map(|assignment| {
            let session = inner.sessions.values().find(|session|session.token.source_id == assignment.instance_id);
            json!({"instanceId":assignment.instance_id,"sourceId":assignment.instance_id,"companionId":assignment.companion_id,
                "publicationHash":assignment.publication_hash,"name":assignment.definition.name,"profileOwned":assignment.ownership.is_some(),
                "connected":session.is_some(),"transport":session.map(|s|s.transport),"armed":session.is_some_and(|s|s.armed),
                "generation":session.map(|s|s.token.generation.to_string()),"sessionId":session.map(|s|&s.token.session_id),
                "operation":session.and_then(|s|s.operation.as_ref())})
        }).collect::<Vec<_>>();
        let pending = inner.pending.iter().map(|(id, pending)| {
            let mut digest = Sha256::new(); digest.update(b"opensimgear.public-companion-pending\0"); digest.update(id.as_bytes());
            json!({"key":format!("sha256:{:x}",digest.finalize()),"name":pending.name,"approved":pending.token.is_some()})
        }).collect::<Vec<_>>();
        let responder = offer.and_then(|offer| inner.pending.iter().find(|(_,pending)|
            pending.offer_id == offer && pending.expires > self.now_ms().max(inner.last_now)))
            .map(|(id,pending)|json!({"requestId":id,"companionId":pending.companion_id,"state":if pending.token.is_some(){"paired"}else{"awaiting-approval"}}));
        publish(
            json!({"clients":clients,"pending":pending,"instances":instances}),
            responder,
        )
    }

    pub(crate) fn connection_authenticated(&self, connection: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .connections
            .contains_key(connection)
    }
    /// Notifications carry no credentials, transport frames, or input values.
    pub fn observe_presence(&self, wake: Arc<NativeWake>) {
        self.presence.observe(wake);
    }

    /// Wake roster readers after a companion transport commits visible status.
    pub fn notify_presence(&self) {
        self.presence.notify();
    }

    /// Wake transport discovery when retained pairing or publication state changes.
    pub fn observe_record_changes(&self, wake: Arc<NativeWake>) {
        self.record_changes.observe(wake);
    }
}
