use super::*;
use sha2::{Digest, Sha256};

const CHANGED: &str = "The standalone USB action route or catalogue changed. Discover the current module actions again.";

impl Worker {
    pub(super) fn standalone_action_invoke(&mut self, key: &str,
        invocation: &crate::actions::StandaloneInvocation, admit: crate::actions::StandaloneAdmission,
    ) -> Result<Value, String> {
        let evidence = self.standalone_action_read(key, Some((
            &invocation.expected_route_hash, invocation.catalogue_revision,
        )))?;
        let route = self.snapshot.route.clone().ok_or(CHANGED)?;
        let invalid = crate::actions::INVALID_STANDALONE_ARGUMENTS;
        let descriptor = evidence["actions"].as_array().and_then(|actions|
            actions.iter().find(|action| action["id"] == invocation.action_id)).ok_or(invalid)?;
        crate::actions::arguments(descriptor, &invocation.values).map_err(|_| invalid.to_owned())?;
        let values = invocation.values.as_array().ok_or(invalid)?.clone();
        let revision = u32::try_from(invocation.catalogue_revision).map_err(|_| invalid)?;
        self.action_admitted(&route, ActionRequest::Invoke {
            catalogue_revision: revision,
            action_id: invocation.action_id.clone(), values,
        }, Some(admit.as_ref())).map_err(|error| {
            if error == crate::actions::UNKNOWN { crate::actions::STANDALONE_OUTCOME_UNCERTAIN.into() } else { error }
        })?;
        self.guard(&route).map_err(|_| crate::actions::STANDALONE_OUTCOME_UNCERTAIN.to_owned())?;
        let catalogue = self.snapshot.actions.as_ref().ok_or(crate::actions::STANDALONE_OUTCOME_UNCERTAIN)?;
        if catalogue["status"] != "ready" || catalogue["ownership"] != evidence["ownership"] {
            return Err(crate::actions::STANDALONE_OUTCOME_UNCERTAIN.into());
        }
        let states = crate::actions::standalone_states(&catalogue["states"]);
        let state = states.iter().find(|state| state["id"] == invocation.action_id)
            .ok_or(crate::actions::STANDALONE_OUTCOME_UNCERTAIN)?;
        Ok(json!({"actionId":invocation.action_id,"values":state["values"],
            "catalogueRevision":invocation.catalogue_revision,"boot":route.boot}))
    }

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
    pub(crate) fn standalone_action_invoke(&self, key: &str,
        invocation: &crate::actions::StandaloneInvocation, admit: crate::actions::StandaloneAdmission,
    ) -> Result<Value, String> {
        let (reply, receiver) = mpsc::channel();
        self.send_worker(Message::StandaloneActionInvoke(key.into(), invocation.clone(), admit, reply))
            .map_err(|error| format!("{CHANGED} {error}"))?;
        receiver.recv().map_err(|_| crate::actions::STANDALONE_OUTCOME_UNCERTAIN.to_owned())?
            .map_err(|error| if error == CLOSED { format!("{CHANGED} {error}") } else { error })
    }

    pub(crate) fn standalone_action_read(&self, key: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
        let (reply, receiver) = mpsc::channel();
        let expected = expected.map(|(hash, revision)| (hash.to_owned(), revision));
        self.send_worker(Message::StandaloneActionRead(key.into(), expected, reply))
            .map_err(|error| format!("{CHANGED} {error}"))?;
        receiver.recv().map_err(|_| CHANGED.to_owned())?
            .map_err(|error| if error == CLOSED { format!("{CHANGED} {error}") } else { error })
    }
}
