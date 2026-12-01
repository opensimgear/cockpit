use super::*;
use crate::profile_session::RunOwner;

pub(crate) struct ControllerLifecyclePlan {
    gateway: String,
    action: String,
    module: Option<String>,
    expected_hash: String,
    owner: Option<RunOwner>,
    client: String,
    adapter: Arc<dyn Adapter>,
}

impl GatewayManager {
    pub(super) fn gateway_controller_lifecycle_preview(
        &self, gateway: &str, action: &str, module: Option<&str>,
    ) -> Result<Value, String> {
        let adapter = self.controller_lifecycle_adapter(gateway)?;
        let mut evidence = adapter.prepare_controller_lifecycle(action, module)?;
        evidence["gatewayId"] = json!(gateway);
        evidence["action"] = json!(action);
        if action == "apply" {
            let hash = evidence.as_object_mut().and_then(|object| object.remove("expectedStateHash"))
                .ok_or("Gateway layout preview omitted its fingerprint.")?;
            evidence["expectedLayoutHash"] = hash;
        }
        Ok(evidence)
    }

    pub(crate) fn prepare_gateway_controller_lifecycle(
        &self, args: &Value, layout: bool, authorization: &McpAuthorization,
    ) -> Result<(ControllerLifecyclePlan, Value), String> {
        let gateway = args["gatewayId"].as_str().ok_or("Provide the gateway ID.")?;
        let action = if layout { "apply" } else { args["action"].as_str().ok_or("Provide the controller action.")? };
        let module = args["moduleId"].as_str();
        let hash_key = if layout { "expectedLayoutHash" } else { "expectedStateHash" };
        let expected_hash = args[hash_key].as_str().ok_or("Provide the reviewed gateway fingerprint.")?;
        let owner = serde_json::from_value(args["expectedActiveOwner"].clone())
            .map_err(|_| "Provide the exact observed active owner or null.")?;
        let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_module_configuration_authority(&owner, authorization)?;
        let adapter = self.controller_lifecycle_adapter(gateway)?;
        let evidence = adapter.prepare_controller_lifecycle(action, module)?;
        if evidence["expectedStateHash"] != expected_hash {
            return Err("The gateway controller or layout changed. Preview the action again.".into());
        }
        Ok((ControllerLifecyclePlan {
            gateway: gateway.into(),
            action: action.into(),
            module: module.map(str::to_owned),
            expected_hash: expected_hash.into(),
            owner,
            client: authorization.client.clone(),
            adapter,
        }, evidence))
    }

    pub(crate) fn mcp_approved_gateway_controller_lifecycle(
        self: &Arc<Self>, plan: &ControllerLifecyclePlan, authorization: McpAuthorization,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            let _admission = self.profile_admission.write().unwrap_or_else(|p| p.into_inner());
            let _configuration = self.configuration_gate.lock().unwrap_or_else(|p| p.into_inner());
            let _commit = self.storage_commit.lock().unwrap_or_else(|p| p.into_inner());
            if authorization.client != plan.client {
                return Err("MCP authorization does not match the reviewed gateway controller requester.".into());
            }
            self.check_module_configuration_authority(&plan.owner, &authorization)?;
            let manager = Arc::downgrade(self);
            let gateway = plan.gateway.clone();
            let expected_adapter = plan.adapter.clone();
            let owner = plan.owner.clone();
            let result = plan.adapter.apply_controller_lifecycle(
                &plan.action, plan.module.as_deref(), &plan.expected_hash, Arc::new(move || {
                    let manager = manager.upgrade().ok_or("Cockpit closed before gateway controller admission.")?;
                    let current = manager.controller_lifecycle_adapter(&gateway)?;
                    if !Arc::ptr_eq(&current, &expected_adapter) {
                        return Err("The gateway session changed. Preview the action again.".into());
                    }
                    manager.check_module_configuration_authority(&owner, &authorization)
                }),
            )?;
            self.invalidate_learning();
            Ok(controller_receipt(plan, &result))
        })();
        self.workspace.changed();
        self.system_inventory_changed();
        match result {
            Ok(state) => json!({"ok":true,"state":{"gatewayControllerLifecycle":state}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn controller_lifecycle_adapter(&self, gateway: &str) -> Result<Arc<dyn Adapter>, String> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner()).get(gateway).cloned()
            .ok_or_else(|| "The CAN gateway session changed or is unavailable. Connect the observed gateway and preview the action again.".into())
    }
}

fn controller_receipt(plan: &ControllerLifecyclePlan, state: &Value) -> Value {
    let modules: Vec<_> = state["modules"].as_array().into_iter().flatten()
        .filter(|module| plan.module.as_ref().is_none_or(|id| module["id"] == id.as_str()))
        .map(|module| json!({"moduleId":module["id"],"online":module["online"],
            "enabled":module["enabled"],"published":module["published"],"profileMatch":module["profileMatch"],
            "activeSlot":module["activeSlot"],"pendingSlot":module["pendingSlot"],"pendingProfileMatch":module["pendingProfileMatch"]}))
        .collect();
    json!({"gatewayId":plan.gateway,"action":plan.action,"modules":modules,
        "needsApply":state["needsApply"],"layoutPending":state["layoutPending"],"layoutError":state["layoutError"]})
}

#[cfg(test)]
impl GatewayManager {
    pub(crate) fn mcp_test_manager_with_controller_lifecycle(
        automatic: bool,
    ) -> (Self, Arc<Mutex<Value>>, Arc<Mutex<Vec<Value>>>) {
        use sha2::{Digest, Sha256};
        const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
        const MODULE: &str = "1234567890abcdef1234567890abcdef";

        struct LifecycleAdapter {
            state: Arc<Mutex<Value>>,
            writes: Arc<Mutex<Vec<Value>>>,
            automatic: bool,
        }

        impl LifecycleAdapter {
            fn evidence(&self, action: &str, module: Option<&str>, state: &Value) -> Result<Value, String> {
                let supported = matches!((self.automatic, action),
                    (true, "enable" | "disable" | "update-profile")
                    | (false, "register" | "unregister" | "apply"));
                if !supported || (action == "apply") != module.is_none()
                    || module.is_some_and(|id| id != MODULE)
                {
                    return Err("This controller action is unavailable for the connected gateway firmware.".into());
                }
                let bytes = serde_json::to_vec(&json!([action, module, self.automatic, state])).unwrap();
                Ok(json!({"action":action,"moduleId":module,"automatic":self.automatic,
                    "needsApply":state["needsApply"],"modules":state["modules"],
                    "expectedStateHash":format!("sha256:{:x}", Sha256::digest(bytes))}))
            }
        }

        impl Adapter for LifecycleAdapter {
            fn request(&self, _: Value) -> Value { json!({"ok":true}) }

            fn prepare_controller_lifecycle(&self, action: &str, module: Option<&str>) -> Result<Value, String> {
                self.evidence(action, module, &self.state.lock().unwrap())
            }

            fn apply_controller_lifecycle(&self, action: &str, module: Option<&str>, hash: &str,
                admit: Arc<dyn Fn() -> Result<(), String> + Send + Sync>,
            ) -> Result<Value, String> {
                let mut state = self.state.lock().unwrap();
                if self.evidence(action, module, &state)?["expectedStateHash"] != hash {
                    return Err("Controller lifecycle evidence changed. Request a new approval.".into());
                }
                admit()?;
                self.writes.lock().unwrap().push(json!({"action":action,"moduleId":module}));
                let selected = &mut state["modules"][0];
                match action {
                    "enable" => { selected["enabled"] = json!(true); selected["published"] = json!(true); }
                    "disable" => { selected["enabled"] = json!(false); selected["published"] = json!(false); }
                    "update-profile" => selected["profileMatch"] = json!(true),
                    "register" => { selected["pendingSlot"] = json!(0); selected["pendingProfileMatch"] = json!(true); }
                    "unregister" => selected["pendingSlot"] = json!(-1),
                    "apply" => {
                        selected["activeSlot"] = selected["pendingSlot"].clone();
                        selected["published"] = json!(selected["pendingSlot"] != -1);
                        selected["profileMatch"] = selected["pendingProfileMatch"].clone();
                    }
                    _ => unreachable!(),
                }
                state["needsApply"] = json!(!self.automatic && action != "apply");
                state["layoutPending"] = state["needsApply"].clone();
                let revision = state["revision"].as_u64().unwrap() + 1;
                state["revision"] = json!(revision);
                Ok(state.clone())
            }

            fn shutdown(&self) {}
        }

        let manager = Self::mcp_test_manager();
        let state = Arc::new(Mutex::new(json!({"revision":1,"needsApply":false,"layoutPending":false,
            "layoutError":null,"modules":[{"id":MODULE,"name":"Lifecycle fixture","online":true,
                "enabled":true,"published":true,"profileMatch":false,"activeSlot":0,
                "pendingSlot":0,"pendingProfileMatch":true}]})));
        let writes = Arc::new(Mutex::new(Vec::new()));
        manager.sessions.lock().unwrap().insert(GATEWAY.into(), Arc::new(LifecycleAdapter {
            state:state.clone(), writes:writes.clone(), automatic,
        }));
        (manager, state, writes)
    }
}
