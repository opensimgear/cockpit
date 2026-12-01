use super::*;
use crate::{actions::{self, StandaloneInvocation}, profile_session::RunOwner};

enum ActionTarget {
    Gateway { gateway: String, module: String, adapter: Arc<dyn Adapter> },
    Usb { key: String },
}

pub(crate) struct StandaloneActionApproval {
    target: ActionTarget,
    selector: Value,
    invocation: StandaloneInvocation,
    owner: Option<RunOwner>,
    client: String,
}

impl GatewayManager {
    pub(crate) fn prepare_standalone_action(
        &self, args: &Value, authorization: &McpAuthorization,
    ) -> Result<(StandaloneActionApproval, Value), String> {
        let owner = serde_json::from_value(args["expectedActiveOwner"].clone())
            .map_err(|_| "Provide the exact observed active owner or null.")?;
        let invocation = StandaloneInvocation {
            expected_route_hash: args["expectedRouteHash"].as_str().ok_or("Provide the native route fingerprint.")?.into(),
            catalogue_revision: args["expectedCatalogueRevision"].as_u64().ok_or("Provide the catalogue revision.")?,
            action_id: args["actionId"].as_str().ok_or("Provide the advertised action ID.")?.into(),
            values: args["values"].clone(),
        };
        let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
        self.check_standalone_action_authority(&owner, authorization)?;
        let selector = args["target"].clone();
        let expected = Some((invocation.expected_route_hash.as_str(), invocation.catalogue_revision));
        let (target, observed) = match selector["kind"].as_str() {
            Some("gateway") => {
                let gateway = selector["gatewayId"].as_str().ok_or("Provide the gateway ID.")?;
                let module = selector["moduleId"].as_str().ok_or("Provide the module ID.")?;
                let adapter = self.standalone_action_adapter(gateway)?;
                let observed = adapter.standalone_action_read(module, expected)?;
                (ActionTarget::Gateway { gateway: gateway.into(), module: module.into(), adapter }, observed)
            }
            Some("usb") => {
                let key = selector["key"].as_str().ok_or("Provide the USB module key.")?;
                (ActionTarget::Usb { key: key.into() }, self.module_usb.standalone_action_read(key, expected)?)
            }
            _ => return Err("Choose a gateway or USB module target.".into()),
        };
        if observed["status"] != "ready" || observed["expectedRouteHash"] != invocation.expected_route_hash
            || observed["catalogueRevision"] != invocation.catalogue_revision
        {
            return Err("The standalone action route or catalogue changed. Discover its current actions again.".into());
        }
        let action = observed["actions"].as_array().into_iter().flatten()
            .find(|action| action["id"] == invocation.action_id).cloned()
            .ok_or("The advertised device actions changed. Select an action from the current catalogue.")?;
        actions::arguments(&action, &invocation.values)
            .map_err(|error| format!("{} {error}", actions::INVALID_STANDALONE_ARGUMENTS))?;
        Ok((StandaloneActionApproval { target, selector, invocation, owner, client: authorization.client.clone() }, action))
    }

    pub(crate) fn mcp_approved_standalone_action(
        self: &Arc<Self>, plan: &StandaloneActionApproval, authorization: McpAuthorization,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            let _admission = self.profile_admission.read().unwrap_or_else(|p| p.into_inner());
            let _configuration = self.configuration_gate.lock().unwrap_or_else(|p| p.into_inner());
            if authorization.client != plan.client {
                return Err("MCP authorization does not match the reviewed device action requester.".into());
            }
            self.check_standalone_action_authority(&plan.owner, &authorization)?;
            let manager = Arc::downgrade(self);
            let owner = plan.owner.clone();
            let gateway = match &plan.target {
                ActionTarget::Gateway { gateway, adapter, .. } => Some((gateway.clone(), adapter.clone())),
                ActionTarget::Usb { .. } => None,
            };
            let admit: actions::StandaloneAdmission = Arc::new(move || {
                let manager = manager.upgrade().ok_or("Cockpit closed before device action admission.")?;
                if let Some((id, approved)) = &gateway {
                    if !Arc::ptr_eq(&manager.standalone_action_adapter(id)?, approved) {
                        return Err("The gateway session changed. Discover the current actions again.".into());
                    }
                }
                manager.check_standalone_action_authority(&owner, &authorization)?;
                manager.invalidate_learning();
                Ok(())
            });
            let mut receipt = match &plan.target {
                ActionTarget::Gateway { module, adapter, .. } => adapter.standalone_action_invoke(module, &plan.invocation, admit)?,
                ActionTarget::Usb { key } => self.module_usb.standalone_action_invoke(key, &plan.invocation, admit)?,
            };
            let outcome = receipt.as_object_mut().ok_or(actions::STANDALONE_OUTCOME_UNCERTAIN)?;
            outcome.insert("target".into(), plan.selector.clone());
            Ok(receipt)
        })();
        self.workspace.changed();
        self.system_inventory_changed();
        match result {
            Ok(state) => json!({"ok":true,"state":{"deviceAction":state}}),
            Err(error) => self.error(&error, None),
        }
    }

    fn check_standalone_action_authority(&self, owner: &Option<RunOwner>, authorization: &McpAuthorization) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) || authorization.epoch.is_none() {
            return Err("Standalone action approval requires an active Cockpit and registered MCP authorization.".into());
        }
        self.check_mcp_authorization(Some(authorization))?;
        let session = self.profile_session.lock().unwrap_or_else(|p| p.into_inner());
        session.check_expected_owner(owner)?;
        session.guard_request("action_invoke")
    }
}

#[cfg(test)]
impl GatewayManager {
    pub(crate) fn mcp_test_manager_with_standalone_action(
    ) -> (Self, Arc<Mutex<Value>>, Arc<Mutex<Vec<Value>>>) {
        use sha2::{Digest, Sha256};
        const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
        const MODULE: &str = "1234567890abcdef1234567890abcdef";
        const ACTION: &str = "relay.set_enabled";

        struct ActionAdapter {
            state: Arc<Mutex<Value>>,
            writes: Arc<Mutex<Vec<Value>>>,
        }

        impl ActionAdapter {
            fn descriptor() -> Value {
                json!({"id":ACTION,"label":"Relay enabled","endpoint":"relay",
                    "semantics":"setter","readable":true,
                    "parameters":[{"id":"enabled","label":"Enabled","type":"boolean"}]})
            }

            fn route_hash(state: &Value) -> String {
                let bytes = serde_json::to_vec(&json!([
                    GATEWAY, MODULE, 7, state["routeGeneration"], 1
                ])).unwrap();
                format!("sha256:{:x}", Sha256::digest(bytes))
            }

            fn snapshot(&self) -> Value {
                let state = self.state.lock().unwrap();
                json!({"status":"ready","boot":7,"catalogueRevision":1,
                    "expectedRouteHash":Self::route_hash(&state),"ownership":null,
                    "actions":[Self::descriptor()],
                    "states":[{"id":ACTION,"values":[state["enabled"]]}]})
            }
        }

        impl Adapter for ActionAdapter {
            fn request(&self, _: Value) -> Value { panic!("standalone actions must not use raw requests") }

            fn standalone_action_read(&self, module: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
                if module != MODULE { return Err("The module identity changed.".into()); }
                let result = self.snapshot();
                if expected.is_some_and(|(hash, revision)| {
                    result["expectedRouteHash"] != hash || result["catalogueRevision"] != revision
                }) {
                    return Err("The action route or catalogue changed.".into());
                }
                Ok(result)
            }

            fn standalone_action_invoke(
                &self,
                module: &str,
                invocation: &crate::actions::StandaloneInvocation,
                admit: crate::actions::StandaloneAdmission,
            ) -> Result<Value, String> {
                if module != MODULE { return Err("The module identity changed.".into()); }
                let mut state = self.state.lock().unwrap();
                if Self::route_hash(&state) != invocation.expected_route_hash
                    || invocation.catalogue_revision != 1
                    || invocation.action_id != ACTION
                {
                    return Err("The standalone action route or catalogue changed.".into());
                }
                let values = crate::actions::arguments(&Self::descriptor(), &invocation.values)?;
                if values.len() != 1 { return Err(crate::actions::INVALID_STANDALONE_ARGUMENTS.into()); }
                admit()?;
                self.writes.lock().unwrap().push(json!({"moduleId":module,
                    "actionId":invocation.action_id,"values":invocation.values}));
                state["enabled"] = invocation.values[0].clone();
                if state["uncertain"] == true {
                    return Err(crate::actions::STANDALONE_OUTCOME_UNCERTAIN.into());
                }
                Ok(json!({"boot":7,"catalogueRevision":1,"actionId":invocation.action_id,
                    "values":invocation.values,"applied":true}))
            }

            fn shutdown(&self) {}
        }

        let manager = Self::mcp_test_manager();
        let state = Arc::new(Mutex::new(json!({"routeGeneration":1,"enabled":false,"uncertain":false})));
        let writes = Arc::new(Mutex::new(Vec::new()));
        manager.sessions.lock().unwrap().insert(GATEWAY.into(), Arc::new(ActionAdapter {
            state:state.clone(), writes:writes.clone(),
        }));
        (manager, state, writes)
    }
}
