use super::*;

impl GatewayManager {
    pub(super) fn standalone_actions_request(&self, request: &Value) -> Result<Value, String> {
        let expected = if request["command"] == "device_actions_state" {
            Some((
                request["expectedRouteHash"].as_str().ok_or("Provide the reviewed action route fingerprint.")?,
                request["expectedCatalogueRevision"].as_u64().ok_or("Provide the observed action catalogue revision.")?,
            ))
        } else {
            None
        };
        let target = &request["target"];
        match target["kind"].as_str() {
            Some("gateway") => {
                let gateway = target["gatewayId"].as_str().ok_or("Provide the gateway ID.")?;
                let module = target["moduleId"].as_str().ok_or("Provide the module ID.")?;
                let adapter = self.standalone_action_adapter(gateway)?;
                adapter.standalone_action_read(module, expected)
            }
            Some("usb") => {
                let key = target["key"].as_str().ok_or("Provide the USB module key.")?;
                self.module_usb.standalone_action_read(key, expected)
            }
            _ => Err("Choose a gateway or USB module target.".into()),
        }
    }

    pub(super) fn standalone_action_adapter(&self, gateway: &str) -> Result<Arc<dyn Adapter>, String> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner()).get(gateway).cloned()
            .ok_or_else(|| "The gateway session changed or is unavailable. Reconnect it and discover actions again.".into())
    }
}

#[cfg(test)]
#[test]
fn standalone_action_tools_page_the_exact_native_read() {
    const GATEWAY: &str = "stm32:1234567890abcdefabcdef12";
    const MODULE: &str = "1234567890abcdef1234567890abcdef";
    struct ActionReader;
    impl Adapter for ActionReader {
        fn request(&self, _: Value) -> Value { panic!("no raw device request"); }
        fn shutdown(&self) {}
        fn standalone_action_read(&self, module: &str, expected: Option<(&str, u64)>) -> Result<Value, String> {
            let hash = format!("sha256:{}", "a".repeat(64));
            if module != MODULE || expected.is_some_and(|stamp| stamp != (hash.as_str(), 2)) {
                return Err("The action catalogue changed.".into());
            }
            Ok(json!({"status":"ready","boot":7,"catalogueRevision":2,"expectedRouteHash":hash,"ownership":null,
                "actions":[{"id":"a"},{"id":"b"}],"states":[{"id":"a","values":[true]},{"id":"b","values":[false]}]}))
        }
    }
    let manager = Arc::new(GatewayManager::mcp_test_manager());
    manager.sessions.lock().unwrap().insert(GATEWAY.into(), Arc::new(ActionReader));
    let tools = crate::mcp_tools::Tools::new(manager);
    let target = json!({"kind":"gateway","gatewayId":GATEWAY,"moduleId":MODULE});
    let list = tools.call("device_actions_list", json!({"target":target,"limit":1}), "fixture");
    let catalogue = &list["data"];
    assert_eq!(catalogue["actions"], json!([{"id":"a"}]), "{list}");
    assert_eq!(catalogue["nextOffset"], 1);
    assert_eq!(catalogue["target"], target);
    assert!(catalogue.get("states").is_none());
    let args = json!({"target":target,"expectedRouteHash":catalogue["expectedRouteHash"],"expectedCatalogueRevision":2,
        "offset":1, "limit":1});
    let state = tools.call("device_actions_state", args.clone(), "fixture");
    assert_eq!(state["data"]["states"], json!([{"id":"b","values":[false]}]), "{state}");
    assert_eq!(state["data"]["nextOffset"], Value::Null);
    assert!(state["data"].get("actions").is_none());
    let mut stale = args;
    stale["expectedCatalogueRevision"] = json!(3);
    assert_eq!(tools.call("device_actions_state", stale, "fixture")["error"]["code"], "revision_conflict");
    let absent = tools.call("device_actions_list", json!({"target":{"kind":"usb","key":"absent"}}), "fixture");
    assert_eq!(absent["error"]["code"], "revision_conflict", "{absent}");
    let forged = json!({"kind":"gateway","gatewayId":GATEWAY,"moduleId":MODULE,"key":"usb"});
    assert_eq!(tools.call("device_actions_list", json!({"target":forged}), "fixture")["error"]["code"], "invalid_arguments");
}
