use super::*;
use std::collections::BTreeSet;

impl GatewayManager {
    pub(crate) fn gateway_history_preview(
        &self, id: &str, client: &str, authorization: Option<&McpAuthorization>,
    ) -> Result<Value, String> {
        let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        self.gateway_history_authority(client, authorization)?;
        self.checked_gateway_history(id).map(public_gateway_history)
    }

    pub(crate) fn mcp_approved_gateway_history_remove(
        &self, id: &str, expected: u64, client: &str, authorization: McpAuthorization,
    ) -> Value {
        self.mcp_approved_gateway_history_remove_with_owner(id, expected, client, authorization, None)
    }

    pub(super) fn mcp_approved_gateway_history_remove_with_owner(
        &self, id: &str, expected: u64, client: &str, authorization: McpAuthorization,
        expected_owner: Option<&Value>,
    ) -> Value {
        let result = (|| {
            // Profile assignments take shared admission. Keep exact references
            // stable from the refreshed review through the storage CAS.
            let _admission = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
            let _game = self.game_admission.read().unwrap_or_else(|p| p.into_inner());
            let _configuration = self.configuration_gate.lock().unwrap_or_else(|p| p.into_inner());
            let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(owner) = expected_owner {
                self.cleanup_execution_owner(owner)?;
                self.games.guard_request(&json!({"command":"claim"}))?;
            }
            self.gateway_history_authority(client, Some(&authorization))?;
            let review = self.checked_gateway_history(id)?;
            if review["revision"] != expected || review["eligible"] != true {
                return Err("The gateway history or profile references changed. Preview the cleanup again.".into());
            }
            let _authorization = self.mcp_authorization_guard(Some(&authorization))?;
            self.ui_preferences.remove_gateway_history(id, expected).map(public_gateway_history)
        })();
        self.device_history_response(result)
    }

    fn gateway_history_authority(&self, client: &str, authorization: Option<&McpAuthorization>) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) || !crate::protocol::identifier(client, 16, 80)
            || authorization.is_some_and(|ticket| ticket.client != client)
        {
            return Err("Gateway history authorization is unavailable.".into());
        }
        self.check_mcp_authorization(authorization)
    }

    fn checked_gateway_history(&self, id: &str) -> Result<Value, String> {
        let gateway = gateway_history_identity(id).ok_or("Choose a canonical remembered gateway ID.")?;
        let mut review = self.ui_preferences.gateway_history_preview(id)?;
        let references = self.gateway_history_profile_references(gateway, &review)?;
        self.guard_gateway_history_absence(gateway, &review["removedModuleIds"])?;
        review["eligible"] = json!(references.is_empty());
        review["profileReferences"] = json!(references);
        Ok(review)
    }

    fn gateway_history_profile_references(&self, gateway: &str, review: &Value) -> Result<Vec<String>, String> {
        let modules = history_ids(&review["relatedModuleIds"])?;
        let registry_ids = self.profile_resources.gateway_history_source_ids(gateway, &modules)?;
        let ids = history_ids(&review["relatedSourceIds"])?;
        let source_ids: BTreeSet<_> = ids.into_iter().chain(registry_ids.iter().map(String::as_str)).collect();
        let profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
        if !profiles.saved_assignments_available() {
            return Err("Saved profile assignments are unavailable or changed. Recover the library before previewing cleanup.".into());
        }
        Ok(source_ids.into_iter().flat_map(|source| profiles.saved_profiles_using_source(source))
            .collect::<BTreeSet<_>>().into_iter().collect())
    }

    fn guard_gateway_history_absence(&self, gateway: &str, removed: &Value) -> Result<(), String> {
        let (backend, _) = gateway.split_once(':').ok_or("Choose a canonical gateway ID.")?;
        let removed = history_ids(removed)?;
        let changed = "Gateway topology changed or is unavailable. Refresh the device inventory before cleanup.";
        let ports = self.provider.complete_ports().map_err(|error| format!("{changed} {error}"))?;
        if ports.iter().any(|port| {
            let identity = port.serial_number.as_deref().and_then(|serial| canonical_id(backend, serial));
            let matches_gateway = identity.as_deref().is_some_and(|id| id.eq_ignore_ascii_case(gateway));
            let unknown_gateway = identity.is_none() && match backend {
                "stm32" => port.manufacturer.as_deref().is_some_and(|name| name.eq_ignore_ascii_case("OpenSimGear"))
                    && port.friendly_name.as_deref().is_some_and(|name| name.to_ascii_lowercase().contains("gateway")),
                "pico" => port.vendor_id.as_deref().is_some_and(|id| id.trim_start_matches("0x").eq_ignore_ascii_case("cafe"))
                    && port.product_id.as_deref().is_some_and(|id| id.trim_start_matches("0x").eq_ignore_ascii_case("4010")),
                _ => false,
            };
            let direct_usb = crate::module_console::candidate_for_explicit(port)
                && port.serial_number.as_deref().and_then(crate::module_console::serial)
                    .is_some_and(|serial| removed.contains(&format!("4f534744{serial}").as_str()));
            matches_gateway || unknown_gateway || direct_usb
        }) {
            return Err(changed.into());
        }
        let sessions: Vec<_> = self.sessions.lock().unwrap_or_else(|p| p.into_inner())
            .iter().filter(|(id, _)| id.as_str() == gateway || !removed.is_empty())
            .map(|(id, adapter)| (id.clone(), adapter.clone())).collect();
        for (id, adapter) in sessions {
            let state = adapter.try_cached_state().ok_or(changed)?;
            if id == gateway {
                if state["connected"] != false || state["reconnecting"] == true
                    || adapter.output_activity() || !adapter.configuration_claims().is_empty()
                {
                    return Err(changed.into());
                }
            } else if state["connected"] == true && state["modules"].as_array().into_iter().flatten()
                .any(|module| module["id"].as_str().is_some_and(|id| removed.contains(&id)))
            {
                return Err(changed.into());
            }
        }
        if !removed.is_empty() && self.module_usb.try_snapshots().ok_or(changed)?.iter().any(|slot| {
            (slot.present || slot.snapshot.connected || slot.snapshot.claimed_by.is_some())
                && slot.snapshot.identity.as_ref().is_some_and(|identity| removed.contains(&identity.module_id.as_str()))
        }) {
            return Err(changed.into());
        }
        Ok(())
    }
}

fn history_ids(value: &Value) -> Result<Vec<&str>, String> {
    value.as_array().ok_or("The gateway history graph is unavailable.")?
        .iter().map(|id| id.as_str().ok_or_else(|| "The gateway history graph has an invalid identity.".to_owned())).collect()
}

#[cfg(test)]
impl GatewayManager {
    pub(crate) fn mcp_test_manager_with_gateway_history(
    ) -> (Self, Arc<Mutex<Result<Vec<PortInfo>, String>>>) {
        struct CompletePorts(Arc<Mutex<Result<Vec<PortInfo>, String>>>);
        impl Provider for CompletePorts {
            fn ports(&self) -> Result<Vec<crate::transport::PortInfo>, String> {
                Ok(self.0.lock().unwrap().clone().unwrap_or_default())
            }
            fn complete_ports(&self) -> Result<Vec<crate::transport::PortInfo>, String> {
                self.0.lock().unwrap().clone()
            }
            fn adapter(&self, _: &str) -> Arc<dyn Adapter> {
                panic!("Gateway history approval must not acquire a gateway adapter")
            }
        }

        let ports = Arc::new(Mutex::new(Ok(Vec::new())));
        let mut manager = Self::mcp_test_manager();
        manager.provider = Arc::new(CompletePorts(ports.clone()));
        (manager, ports)
    }
}

fn public_gateway_history(mut result: Value) -> Value {
    let fields = result.as_object_mut().expect("native gateway history result");
    for field in ["relatedSourceIds", "relatedModuleIds", "removedModuleIds"] {
        fields.remove(field);
    }
    result
}

pub(crate) fn gateway_history_identity(id: &str) -> Option<&str> {
    let gateway = id.strip_prefix("gateway:")?;
    let (backend, serial) = gateway.split_once(':')?;
    (canonical_id(backend, serial).as_deref() == Some(gateway)).then_some(gateway)
}
