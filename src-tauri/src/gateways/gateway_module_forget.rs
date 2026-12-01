use super::*;
use crate::profile_session::RunOwner;

#[cfg(test)]
mod batch_tests {
    use super::*;

    #[test]
    fn module_batch_allows_only_exact_verified_roster_subtraction() {
        let original = json!({"batchContextHash":"context", "batchTargetHash":"target",
            "batchRoster":[{"moduleId":"a","fingerprint":"one"},{"moduleId":"b","fingerprint":"two"}]});
        let mut fresh = original.clone();
        fresh["batchRoster"] = json!([{"moduleId":"b","fingerprint":"two"}]);
        let removed = vec!["a".into()];
        assert!(GatewayManager::gateway_module_forget_batch_matches(&original, &fresh, &removed));
        assert!(!GatewayManager::gateway_module_forget_batch_matches(&original, &fresh, &[]));
        assert!(!GatewayManager::gateway_module_forget_batch_matches(&original, &fresh, &["missing".into()]));
        assert!(!GatewayManager::gateway_module_forget_batch_matches(&original, &fresh, &["a".into(), "a".into()]));
        for field in ["batchContextHash", "batchTargetHash"] {
            let mut changed = fresh.clone();
            changed[field] = json!("changed");
            assert!(!GatewayManager::gateway_module_forget_batch_matches(&original, &changed, &removed));
        }
        fresh["batchRoster"][0]["fingerprint"] = json!("changed");
        assert!(!GatewayManager::gateway_module_forget_batch_matches(&original, &fresh, &removed));
        assert!(!GatewayManager::gateway_module_forget_batch_matches(&json!({}), &json!({}), &[]));
    }

    #[test]
    fn module_batch_fixture_fences_configuration_unrelated_rows_and_adapter_replacement() {
        const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
        const FIRST: &str = "1234567890abcdef1234567890abcdef";
        const SECOND: &str = "2234567890abcdef1234567890abcdef";
        let (manager, state, _) = GatewayManager::mcp_test_manager_with_gateway_module_forget_batch();
        let original = manager.gateway_module_forget_evidence(GATEWAY, SECOND).unwrap();
        for field in ["config", "boot", "topology"] {
            state.lock().unwrap()[field] = json!("changed");
            let fresh = manager.gateway_module_forget_evidence(GATEWAY, SECOND).unwrap();
            assert!(!GatewayManager::gateway_module_forget_batch_matches(&original, &fresh, &[]));
            state.lock().unwrap().as_object_mut().unwrap().remove(field);
        }
        state.lock().unwrap()["forgotten"] = json!(true);
        let fresh = manager.gateway_module_forget_evidence(GATEWAY, SECOND).unwrap();
        assert!(GatewayManager::gateway_module_forget_batch_matches(&original, &fresh, &[FIRST.into()]));
        manager.mcp_test_replace_gateway_module_forget_session(GATEWAY);
        let replaced = manager.gateway_module_forget_evidence(GATEWAY, SECOND).unwrap();
        assert!(!GatewayManager::gateway_module_forget_batch_matches(&original, &replaced, &[FIRST.into()]));
        manager.shutdown();
    }
}

pub(crate) struct GatewayModuleForget {
    gateway: String,
    module: String,
    roster_hash: String,
    owner: Option<RunOwner>,
    client: String,
    adapter: Arc<dyn Adapter>,
}

#[cfg(test)]
impl GatewayManager {
    pub(crate) fn mcp_test_replace_gateway_module_forget_session(&self, gateway: &str) {
        struct Replacement(Arc<dyn Adapter>);
        impl Adapter for Replacement {
            fn request(&self, request: Value) -> Value { self.0.request(request) }
            fn prepare_module_forget(&self, module: &str) -> Result<Value, String> { self.0.prepare_module_forget(module) }
            fn apply_module_forget(&self, module: &str, hash: &str,
                admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
            ) -> Result<Value, String> { self.0.apply_module_forget(module, hash, admit) }
            fn shutdown(&self) {}
        }
        let mut sessions = self.sessions.lock().unwrap();
        let old = sessions.remove(gateway).unwrap();
        sessions.insert(gateway.into(), Arc::new(Replacement(old)));
    }

    pub(crate) fn mcp_test_manager_with_gateway_module_forget(
    ) -> (Self, Arc<Mutex<Value>>, Arc<std::sync::atomic::AtomicUsize>) {
        Self::mcp_test_gateway_module_forget_fixture(false)
    }

    pub(crate) fn mcp_test_manager_with_gateway_module_forget_batch(
    ) -> (Self, Arc<Mutex<Value>>, Arc<std::sync::atomic::AtomicUsize>) {
        Self::mcp_test_gateway_module_forget_fixture(true)
    }

    fn mcp_test_gateway_module_forget_fixture(batch: bool
    ) -> (Self, Arc<Mutex<Value>>, Arc<std::sync::atomic::AtomicUsize>) {
        use osg_profiles::resources::{EvidenceKind, IdentityEvidence, Observation, ResourceType};
        use sha2::{Digest, Sha256};
        use std::sync::atomic::{AtomicUsize, Ordering};
        const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
        const MODULE: &str = "1234567890abcdef1234567890abcdef";
        const SECOND: &str = "2234567890abcdef1234567890abcdef";
        struct ConnectedAdapter {
            state: Arc<Mutex<Value>>,
            writes: Arc<AtomicUsize>,
        }
        impl ConnectedAdapter {
            fn evidence(state: &Value, module: &str) -> Result<Value, String> {
                let target = if module == MODULE { state } else if module == SECOND { &state["second"] } else { &Value::Null };
                if target["forgotten"] != false || target["online"] != false {
                    return Err("The CAN roster changed. Preview the offline module again.".into());
                }
                let hash = |value: &Value| format!("sha256:{:x}", Sha256::digest(serde_json::to_vec(value).unwrap()));
                let rows: Vec<_> = [(MODULE,state),(SECOND,&state["second"])].into_iter()
                    .filter(|(_, row)| row["forgotten"] == false)
                    .map(|(id, row)| json!({"moduleId":id,"fingerprint":hash(&json!([
                        row["online"],row["boot"],row["config"],row["topology"]
                    ]))})).collect();
                Ok(json!({"moduleId":module,"name":"Remembered CAN panel","online":false,"boot":7,
                    "batchContextHash":hash(&json!([state["revision"]])),"batchRoster":rows,
                    "batchTargetHash":hash(&target["config"]),
                    "expectedRosterHash":format!("sha256:{:x}", Sha256::digest(serde_json::to_vec(state).unwrap()))}))
            }
        }
        impl Adapter for ConnectedAdapter {
            fn request(&self, _: Value) -> Value { json!({"ok":true}) }
            fn prepare_module_forget(&self, module: &str) -> Result<Value, String> {
                Self::evidence(&self.state.lock().unwrap(), module)
            }
            fn apply_module_forget(&self, module: &str, hash: &str,
                admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
            ) -> Result<Value, String> {
                let mut state = self.state.lock().unwrap();
                if Self::evidence(&state, module)?["expectedRosterHash"] != hash {
                    return Err("The CAN roster changed. Preview the offline module again.".into());
                }
                admit()?;
                self.writes.fetch_add(1, Ordering::SeqCst);
                if module == MODULE { state["forgotten"] = json!(true); }
                else { state["second"]["forgotten"] = json!(true); }
                Ok(json!({"connected":true,"modules":[]}))
            }
            fn shutdown(&self) {}
        }
        let mut manager = Self::mcp_test_manager();
        let state = Arc::new(Mutex::new(json!({"online":false,"revision":1,"forgotten":false})));
        if batch {
            state.lock().unwrap()["second"] = json!({"online":false,"forgotten":false});
        }
        let writes = Arc::new(AtomicUsize::new(0));
        manager.sessions.lock().unwrap().insert(GATEWAY.into(), Arc::new(ConnectedAdapter {
            state: state.clone(), writes: writes.clone(),
        }));
        let scope = format!("gateway:{GATEWAY}");
        manager.profile_resources = Arc::new(crate::profile_resources::Runtime::new(None, Arc::new(move |revision| {
            let observation = Observation {
                key: MODULE.into(), name: "Remembered CAN panel".into(), resource_type: ResourceType::OsgModule,
                evidence: vec![IdentityEvidence { kind: EvidenceKind::Serial, value: MODULE.into() }],
                attributes: crate::profile_resources::attributes([("gatewayId", GATEWAY.into()), ("moduleId", MODULE.into())]),
                diagnostics: vec![], route: None, ports: None,
            };
            let mut observations = vec![observation.clone()];
            if batch {
                let mut second = observation;
                second.key = SECOND.into();
                second.evidence[0].value = SECOND.into();
                second.attributes = crate::profile_resources::attributes([("gatewayId", GATEWAY.into()), ("moduleId", SECOND.into())]);
                observations.push(second);
            }
            vec![(scope.clone(), Ok(crate::profile_resources::batch(&scope, "forget-fixture", revision, observations)))]
        }), false));
        manager.profile_resources.refresh_native().unwrap();
        (manager, state, writes)
    }
}

impl GatewayManager {
    /// Only successful removals from this approved batch may explain a changed roster.
    pub(super) fn gateway_module_forget_batch_matches(original: &Value, fresh: &Value, removed: &[String]) -> bool {
        use std::collections::BTreeSet;
        if ["batchContextHash", "batchTargetHash"].iter().any(|field|
            original[*field].as_str().is_none() || original[*field] != fresh[*field]) {
            return false;
        }
        let (Some(before), Some(after)) = (original["batchRoster"].as_array(), fresh["batchRoster"].as_array()) else {
            return false;
        };
        // Automatic CAN gateways expose at most 32 remembered modules.
        if before.len() > 32 || after.len() > 32 { return false; }
        let identities = |rows: &[Value]| -> Option<BTreeSet<String>> {
            rows.iter().map(|row| {
                row["fingerprint"].as_str()?;
                Some(row["moduleId"].as_str()?.to_owned())
            }).collect()
        };
        let (Some(before_ids), Some(after_ids)) = (identities(before), identities(after)) else { return false; };
        let removed_ids: BTreeSet<_> = removed.iter().cloned().collect();
        if before_ids.len() != before.len() || after_ids.len() != after.len()
            || removed_ids.len() != removed.len() || !removed_ids.is_subset(&before_ids) {
            return false;
        }
        let expected: Vec<_> = before.iter().filter(|row|
            !removed_ids.contains(row["moduleId"].as_str().unwrap())).collect();
        expected.len() == after.len() && expected.into_iter().zip(after).all(|(a, b)| a == b)
    }

    pub(super) fn gateway_module_forget_evidence(&self, gateway: &str, module: &str) -> Result<Value, String> {
        let adapter = self.gateway_module_forget_adapter(gateway)?;
        self.module_forget_evidence(&adapter, gateway, module)
    }

    fn module_forget_evidence(&self, adapter: &Arc<dyn Adapter>, gateway: &str, module: &str) -> Result<Value, String> {
        let mut evidence = adapter.prepare_module_forget(module)?;
        if let Some(context) = evidence["batchContextHash"].as_str() {
            use sha2::{Digest, Sha256};
            // Hash the in-process session identity; never expose an address.
            evidence["batchContextHash"] = json!(format!("sha256:{:x}", Sha256::digest(
                format!("{context}:{:p}", Arc::as_ptr(adapter)).as_bytes())));
        }
        let references = self.gateway_module_profile_references(gateway, module)?;
        evidence["gatewayId"] = json!(gateway);
        evidence["eligible"] = json!(references.is_empty());
        evidence["profileReferences"] = json!(references);
        Ok(evidence)
    }

    pub(crate) fn prepare_gateway_module_forget(
        &self, args: &Value, authorization: &McpAuthorization,
    ) -> Result<GatewayModuleForget, String> {
        let gateway = args["gatewayId"].as_str().ok_or("Provide the gateway ID.")?;
        let module = args["moduleId"].as_str().ok_or("Provide the module ID.")?;
        let roster_hash = args["expectedRosterHash"].as_str().ok_or("Provide the reviewed roster fingerprint.")?;
        let owner = serde_json::from_value(args["expectedActiveOwner"].clone())
            .map_err(|_| "Provide the exact observed active owner or null.")?;
        let _profile = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_module_configuration_authority(&owner, authorization)?;
        let adapter = self.gateway_module_forget_adapter(gateway)?;
        let evidence = self.module_forget_evidence(&adapter, gateway, module)?;
        if evidence["expectedRosterHash"] != roster_hash {
            return Err("The CAN roster changed. Preview the offline module again.".into());
        }
        if args.get("batchContextHash").is_some()
            && ["batchContextHash", "batchRoster", "batchTargetHash"].iter()
                .any(|field| evidence[*field] != args[*field])
        {
            return Err("The CAN gateway session or module evidence changed. Review cleanup again.".into());
        }
        if evidence["eligible"] != true {
            return Err("Saved profiles still reference this CAN module.".into());
        }
        Ok(GatewayModuleForget {
            gateway: gateway.into(),
            module: module.into(),
            roster_hash: roster_hash.into(),
            owner,
            client: authorization.client.clone(),
            adapter,
        })
    }

    pub(crate) fn mcp_approved_gateway_module_forget(
        self: &Arc<Self>, plan: &GatewayModuleForget, authorization: McpAuthorization,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            // Saved profile edits take shared admission. Keep references stable through the write.
            let _profile = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
            let _configuration = self.configuration_gate.lock().unwrap_or_else(|p| p.into_inner());
            let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            if authorization.client != plan.client {
                return Err("MCP authorization does not match the reviewed cleanup requester.".into());
            }
            self.check_module_configuration_authority(&plan.owner, &authorization)?;
            let manager = Arc::downgrade(self);
            let gateway = plan.gateway.clone();
            let module = plan.module.clone();
            let owner = plan.owner.clone();
            let expected_adapter = plan.adapter.clone();
            plan.adapter.apply_module_forget(&plan.module, &plan.roster_hash, Arc::new(move || {
                let manager = manager.upgrade().ok_or("Cockpit closed before module removal admission.")?;
                let adapter = manager.gateway_module_forget_adapter(&gateway)?;
                if !Arc::ptr_eq(&adapter, &expected_adapter) {
                    return Err("The CAN gateway session changed. Preview the offline module again.".into());
                }
                if !manager.gateway_module_profile_references(&gateway, &module)?.is_empty() {
                    return Err("Saved profile references changed. Preview the offline module again.".into());
                }
                manager.check_module_configuration_authority(&owner, &authorization)
            }))?;
            Ok(json!({"gatewayId":plan.gateway,"moduleId":plan.module,"forgotten":true}))
        })();
        self.workspace.changed();
        self.system_inventory_changed();
        match result {
            Ok(state) => json!({"ok":true,"state":{"gatewayModuleForget":state}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn gateway_module_forget_adapter(&self, gateway: &str) -> Result<Arc<dyn Adapter>, String> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner()).get(gateway).cloned()
            .ok_or_else(|| "The CAN gateway session changed or is unavailable. Connect the observed gateway before removing its remembered module.".into())
    }

    fn gateway_module_profile_references(&self, gateway: &str, module: &str) -> Result<Vec<String>, String> {
        let sources = self.profile_resources.gateway_module_source_ids(gateway, module)?;
        let profiles = self.profiles.lock().unwrap_or_else(|p| p.into_inner());
        if !profiles.saved_assignments_available() {
            return Err("Saved profile assignments are unavailable or changed. Recover the profile library and preview again.".into());
        }
        let mut references = Vec::new();
        for source in sources {
            references.extend(profiles.saved_profiles_using_source(&source));
        }
        references.sort_unstable();
        references.dedup();
        Ok(references)
    }
}
