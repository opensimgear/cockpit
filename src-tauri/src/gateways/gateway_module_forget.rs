use super::*;
use crate::profile_session::RunOwner;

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
        use osg_profiles::resources::{EvidenceKind, IdentityEvidence, Observation, ResourceType};
        use sha2::{Digest, Sha256};
        use std::sync::atomic::{AtomicUsize, Ordering};
        const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
        const MODULE: &str = "1234567890abcdef1234567890abcdef";
        struct ConnectedAdapter {
            state: Arc<Mutex<Value>>,
            writes: Arc<AtomicUsize>,
        }
        impl ConnectedAdapter {
            fn evidence(state: &Value, module: &str) -> Result<Value, String> {
                if module != MODULE || state["forgotten"] == true || state["online"] != false {
                    return Err("The CAN roster changed. Preview the offline module again.".into());
                }
                Ok(json!({"moduleId":module,"name":"Remembered CAN panel","online":false,"boot":7,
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
                state["forgotten"] = json!(true);
                Ok(json!({"connected":true,"modules":[]}))
            }
            fn shutdown(&self) {}
        }
        let mut manager = Self::mcp_test_manager();
        let state = Arc::new(Mutex::new(json!({"online":false,"revision":1,"forgotten":false})));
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
            vec![(scope.clone(), Ok(crate::profile_resources::batch(&scope, "forget-fixture", revision, vec![observation])))]
        }), false));
        manager.profile_resources.refresh_native().unwrap();
        (manager, state, writes)
    }
}

impl GatewayManager {
    pub(super) fn gateway_module_forget_evidence(&self, gateway: &str, module: &str) -> Result<Value, String> {
        let adapter = self.gateway_module_forget_adapter(gateway)?;
        self.module_forget_evidence(&adapter, gateway, module)
    }

    fn module_forget_evidence(&self, adapter: &Arc<dyn Adapter>, gateway: &str, module: &str) -> Result<Value, String> {
        let mut evidence = adapter.prepare_module_forget(module)?;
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
