use super::*;
use sha2::{Digest, Sha256};

const ACKNOWLEDGE: &str = "profile_retired_recovery_acknowledge";

fn target_id(reference: &crate::profile_retired_recovery::JournalRef) -> Result<String, String> {
    let bytes = serde_json::to_vec(reference).map_err(|error| error.to_string())?;
    Ok(format!("sha256:{:x}", Sha256::digest(bytes)))
}

#[cfg(test)]
#[test]
fn generic_mcp_dispatch_cannot_acknowledge_retired_output() {
    let (manager, reference) = GatewayManager::mcp_test_manager_with_retired_output();
    let client = "retired-cleanup-client";
    let call = json!({"command": ACKNOWLEDGE, "clientId": client, "reference": reference});
    let passive = manager.mcp_request(call.clone());
    assert_eq!(passive["ok"], false);
    assert!(passive["error"].as_str().unwrap().contains("approval"));
    manager.mcp_authorize_client(client, true);
    let registered = manager.request(call);
    assert_eq!(registered["ok"], false);
    assert!(registered["error"].as_str().unwrap().contains("approval"));
    assert_eq!(manager.retired_recovery.status().outputs.len(), 1);
}

fn exact_request(request: &Value, authorization: &McpAuthorization, approved: bool) -> bool {
    let Some(fields) = request.as_object() else {
        return false;
    };
    let expected = if approved {
        &["command", "clientId", "reference", "target"][..]
    } else {
        &["command", "clientId", "reference"][..]
    };
    request["command"] == ACKNOWLEDGE
        && request["clientId"].as_str() == Some(authorization.client.as_str())
        && authorization.epoch.is_some()
        && fields.keys().all(|key| expected.contains(&key.as_str()))
        && expected.iter().all(|key| fields.contains_key(*key))
}

impl GatewayManager {
    /// Return a passive, exact native summary suitable for a human approval prompt.
    pub(crate) fn mcp_retired_recovery_acknowledgement_preview(
        &self,
        request: &Value,
        authorization: &McpAuthorization,
    ) -> Result<(String, String, u64), String> {
        if !exact_request(request, authorization, false) {
            return Err("MCP approval does not authorize this retained output preview.".into());
        }
        if self.closed.load(Ordering::Acquire) {
            return Err("Cockpit gateway manager has closed.".into());
        }
        self.check_mcp_authorization(Some(authorization))?;
        let reference: crate::profile_retired_recovery::JournalRef =
            serde_json::from_value(request["reference"].clone())
                .map_err(|_| "Choose the exact inspected native retained output reference.")?;
        let output = self
            .retired_recovery
            .preview_acknowledgement(&reference)?
            .ok_or(
            "The retained output owner or journal changed; inspect its exact current reference.",
        )?;
        let identity = match &reference.id {
            crate::profile_retired_recovery::JournalId::Manual => "Manual",
            crate::profile_retired_recovery::JournalId::Companion { .. } => "Companion",
        };
        let phase = match output.phase {
            osg_virtual_controller::output_journal::Phase::Intent => "intent",
            osg_virtual_controller::output_journal::Phase::Releasing => "releasing",
            _ => unreachable!("phase was checked above"),
        };
        let slots = output
            .slots
            .iter()
            .map(u8::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let summary = format!(
            "{identity}; owner {} gen {}; {phase}; slots {slots}",
            reference.owner.session, reference.owner.generation.0,
        );
        Ok((
            target_id(&reference)?,
            summary,
            reference.owner.generation.0,
        ))
    }

    /// Commit the exact previewed acknowledgement with a final requester ticket
    /// and expiry check inside the SQLite transaction that clears the journal.
    pub(crate) fn mcp_approved_retired_recovery_acknowledgement(
        &self,
        request: Value,
        authorization: McpAuthorization,
    ) -> Value {
        if !exact_request(&request, &authorization, true) {
            return self.error(
                "MCP approval does not authorize this command or client.",
                None,
            );
        }
        let reference: crate::profile_retired_recovery::JournalRef =
            match serde_json::from_value(request["reference"].clone()) {
                Ok(reference) => reference,
                Err(_) => {
                    return self.error(
                        "Choose the exact inspected native retained output reference.",
                        None,
                    )
                }
            };
        let expected_target = match target_id(&reference) {
            Ok(target) => target,
            Err(error) => return self.error(&error, None),
        };
        if request["target"].as_str() != Some(expected_target.as_str()) {
            return self.error(
                "The retained output approval target changed; inspect its exact current reference.",
                None,
            );
        }
        if self.closed.load(Ordering::Acquire) {
            return self.error("Cockpit gateway manager has closed.", None);
        }
        let result = (|| -> Result<(), String> {
            let _admission = self
                .profile_admission
                .write()
                .unwrap_or_else(|p| p.into_inner());
            let _commit = self
                .storage_commit
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            if self.closed.load(Ordering::Acquire) {
                return Err("Cockpit is stopped for restore. Restart to continue.".into());
            }
            self.check_mcp_authorization(Some(&authorization))?;
            self.profile_session
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .guard_request("claim")?;
            self.retired_recovery.acknowledge_admitted(&reference, || {
                self.check_mcp_authorization(Some(&authorization))
            })
        })();
        match result {
            Ok(()) => json!({"ok":true,"state":{"retiredRecovery":self.retired_recovery.status()}}),
            Err(error) => self.error(&error, None),
        }
    }
}
