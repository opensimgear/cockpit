use super::*;
use sha2::{Digest, Sha256};

const CHANGED: &str = "The standalone USB action route or catalogue changed. Discover the current module actions again.";

impl Worker {
    pub(super) fn standalone_action_read(&mut self, key: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
        self.status().map_err(|error| format!("{CHANGED} {error}"))?;
        let route = self.snapshot.route.clone().filter(|_| self.snapshot.connected).ok_or(CHANGED)?;
        // Refresh descriptors as well as state, so reused firmware revision numbers
        // cannot preserve a stale contract or ownership capability.
        self.describe(&route).map_err(|error| {
            if self.snapshot.route.as_ref() != Some(&route) { format!("{CHANGED} {error}") } else { error }
        })?;
        self.guard(&route).map_err(|error| format!("{CHANGED} {error}"))?;
        let catalogue = self.snapshot.actions.as_ref().ok_or(CHANGED)?;
        let status = catalogue["status"].as_str().filter(|status| matches!(*status, "ready" | "unsupported"))
            .ok_or(CHANGED)?;
        let unsupported = status == "unsupported";
        let actions = if unsupported { Vec::new() } else { crate::actions::standalone_descriptors(&catalogue["actions"]) };
        let ownership = if unsupported { Value::Null } else { catalogue["ownership"].clone() };
        let revision = if unsupported { Value::Null } else { catalogue["catalogueRevision"].clone() };
        let bytes = serde_json::to_vec(&json!([key, self.instance, route, status, revision, actions, ownership]))
            .map_err(|_| "Cannot encode standalone USB action evidence.")?;
        let hash = format!("sha256:{:x}", Sha256::digest(bytes));
        if expected.is_some_and(|(expected_hash, expected_revision)| {
            expected_hash != hash || revision.as_u64() != Some(expected_revision)
        }) {
            return Err(CHANGED.into());
        }
        Ok(json!({"status":status,"catalogueRevision":revision,"actions":actions,"ownership":ownership,
            "states":if unsupported { Vec::new() } else { crate::actions::standalone_states(&catalogue["states"]) },
            "expectedRouteHash":hash,"boot":route.boot}))
    }
}

impl ModuleUsbService {
    pub(crate) fn standalone_action_read(&self, key: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
        let (reply, receiver) = mpsc::channel();
        let expected = expected.map(|(hash, revision)| (hash.to_owned(), revision));
        self.send_worker(Message::StandaloneActionRead(key.into(), expected, reply))
            .map_err(|error| format!("{CHANGED} {error}"))?;
        receiver.recv().map_err(|_| CHANGED.to_owned())?
            .map_err(|error| if error == CLOSED { format!("{CHANGED} {error}") } else { error })
    }
}
