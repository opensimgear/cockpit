use super::{
    controller_lifecycle::{canonical_gateway_id, canonical_module_id},
    *,
};
use std::collections::BTreeSet;

fn cleanup_target_id(target: &Value) -> Result<String, Value> {
    let invalid = || {
        failure(
            "invalid_arguments",
            "Provide a canonical identity for each cleanup target.",
            false,
        )
    };
    match target["kind"].as_str() {
        Some("controller") => {
            let id = text(target, "sourceId")?;
            canonical_uuid(id)
                .then(|| format!("controller:{id}"))
                .ok_or_else(invalid)
        }
        Some("companion") => {
            let id = text(target, "companionId")?;
            (crate::protocol::identifier(id, 1, 64) && id.as_bytes()[0].is_ascii_alphanumeric())
                .then(|| format!("companion:{id}"))
                .ok_or_else(invalid)
        }
        Some("gateway-module") => {
            let gateway = text(target, "gatewayId")?;
            let module = text(target, "moduleId")?;
            (canonical_gateway_id(gateway, true) && canonical_module_id(module))
                .then(|| format!("gateway-module:{gateway}/{module}"))
                .ok_or_else(invalid)
        }
        Some("remembered") => {
            let id = text(target, "id")?;
            if id.chars().any(char::is_control)
                || id.len() > 512
                || id.starts_with("gateway:")
                    && crate::gateways::gateway_history_identity(id).is_none()
            {
                return Err(invalid());
            }
            Ok(format!("remembered:{id}"))
        }
        _ => Err(invalid()),
    }
}

impl Tools {
    pub(super) fn devices_cleanup_preview(
        &self,
        args: &Value,
        client: &str,
    ) -> Result<Value, Value> {
        let targets = args["targets"]
            .as_array()
            .ok_or_else(|| failure("invalid_arguments", "Choose cleanup targets.", false))?;
        let ids = targets
            .iter()
            .map(cleanup_target_id)
            .collect::<Result<Vec<_>, _>>()?;
        if ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
            return Err(failure(
                "invalid_arguments",
                "Each cleanup target must be unique.",
                false,
            ));
        }
        let mut entries = Vec::with_capacity(targets.len());
        for (id, target) in ids.into_iter().zip(targets) {
            let evidence = self.native(
                "device_cleanup_review",
                json!({"target":target}),
                client,
                Some("deviceCleanup"),
            );
            let mut item = match evidence {
                Ok(review) if review["eligible"].is_boolean() => review,
                Ok(_) => {
                    return Err(failure(
                        "invalid_native_result",
                        "Cockpit did not return valid cleanup eligibility.",
                        false,
                    ))
                }
                Err(error) => json!({"eligible":false,"profileReferences":[],"effect":null,
                    "reason":error["error"]["message"],"code":error["error"]["code"]}),
            };
            item["id"] = json!(id);
            item["target"] = target.clone();
            entries.push(item);
        }
        self.cleanup_previews
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(client, json!(entries), Instant::now())
    }
}

#[cfg(test)]
#[test]
fn cleanup_preview_keeps_order_and_is_read_only_for_mixed_targets() {
    let root = crate::test_directory();
    let (manager, remembered, observed) =
        GatewayManager::mcp_test_manager_with_reassignment(root.path().join("controllers.json"));
    let tools = Tools::new(Arc::new(manager));
    let offline = json!({"kind":"controller","sourceId":remembered});
    let current = json!({"kind":"controller","sourceId":observed});
    let absent = json!({"kind":"remembered","id":"missing-history"});
    let module = json!({"kind":"gateway-module","gatewayId":"stm32:1234567890abcdefabcdef12",
        "moduleId":"1234567890abcdef1234567890abcdef"});
    let companion = json!({"kind":"companion","companionId":"missing-panel"});
    let result = tools.call(
        "devices_cleanup_preview",
        json!({"targets":[offline,current,absent,module,companion]}),
        "batch-preview-fixture",
    );
    let targets = result["data"]["targets"]
        .as_array()
        .unwrap_or_else(|| panic!("{result}"));
    assert_eq!(
        targets
            .iter()
            .map(|target| target["target"].clone())
            .collect::<Vec<_>>(),
        vec![offline.clone(), current, absent, module, companion]
    );
    assert_eq!(
        targets
            .iter()
            .map(|target| target["eligible"].as_bool().unwrap())
            .collect::<Vec<_>>(),
        vec![true, false, false, false, false]
    );
    assert_eq!(targets[0]["id"], format!("controller:{remembered}"));
    assert_eq!(
        targets[3]["id"],
        "gateway-module:stm32:1234567890abcdefabcdef12/1234567890abcdef1234567890abcdef"
    );
    assert_eq!(targets[4]["id"], "companion:missing-panel");
    assert!(super::controller_lifecycle::native_sha256(
        result["data"]["previewHash"].as_str().unwrap()
    ));
    assert_eq!(
        tools.call(
            "devices_cleanup_preview",
            json!({"targets":[offline,offline]}),
            "batch-preview-fixture"
        )["error"]["code"],
        "invalid_arguments"
    );
    assert_eq!(
        tools.call(
            "devices_cleanup_preview",
            json!({"targets":[]}),
            "batch-preview-fixture"
        )["error"]["code"],
        "invalid_arguments"
    );
    let rediscovered = tools.call(
        "controller_forget_preview",
        json!({"sourceId":remembered}),
        "batch-preview-fixture",
    );
    assert_eq!(rediscovered["ok"], true, "{rediscovered}");
}
