use super::*;
use crate::{profile_session::RunOwner, stm32::CanConfigurationApproval};

impl GatewayManager {
    pub(crate) fn mcp_can_configuration_preview(
        &self,
        gateway: &str,
        module: &str,
        reset: bool,
        owner: &Option<RunOwner>,
        authorization: &McpAuthorization,
    ) -> Result<CanConfigurationApproval, String> {
        let _profile = self
            .profile_admission
            .read()
            .unwrap_or_else(|p| p.into_inner());
        let _configuration = self
            .configuration_gate
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        self.check_module_configuration_authority(owner, authorization)?;
        if reset {
            self.check_can_reset_route(module)?;
        }
        self.can_configuration_adapter(gateway)?
            .prepare_can_configuration(module, &authorization.client, reset)
    }

    pub(crate) fn mcp_approved_can_configuration(
        self: &Arc<Self>,
        gateway: &str,
        plan: &CanConfigurationApproval,
        owner: &Option<RunOwner>,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            if plan.requester() != authorization.client.as_str() {
                return Err(
                    "MCP authorization does not match the original CAN setup requester.".into(),
                );
            }
            let _profile = self
                .profile_admission
                .read()
                .unwrap_or_else(|p| p.into_inner());
            let _configuration = self
                .configuration_gate
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let _commit = self
                .storage_commit
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            self.check_module_configuration_authority(owner, &authorization)?;
            let adapter = self.can_configuration_adapter(gateway)?;
            let manager = Arc::downgrade(self);
            let module = plan.module_id().to_owned();
            let reset = plan.reset();
            adapter.apply_can_configuration(
                plan,
                Arc::new(move || {
                    let manager = manager
                        .upgrade()
                        .ok_or("Cockpit closed before CAN setup admission.")?;
                    if reset {
                        manager.check_can_reset_route(&module)?;
                    }
                    manager.check_mcp_authorization(Some(&authorization))
                }),
            )
        })();
        self.workspace.changed();
        match result {
            Ok(state) => self.decorate(json!({"ok":true,"state":state}), Some(gateway)),
            Err(error) => self.error(&error, Some(gateway)),
        }
    }

    fn can_configuration_adapter(&self, gateway: &str) -> Result<Arc<dyn Adapter>, String> {
        self.sessions.lock().unwrap_or_else(|p| p.into_inner()).get(gateway).cloned()
            .ok_or_else(|| "The CAN gateway session changed or is unavailable. Connect the observed gateway before configuring it.".into())
    }

    fn check_can_reset_route(&self, module: &str) -> Result<(), String> {
        crate::module_configuration_routes::evaluate(
            &self.module_usb.snapshots(),
            &self.cached_gateways(),
            module,
        )
        .map(|_| ())
    }
}

#[cfg(test)]
#[test]
fn generic_mcp_routes_cannot_reset_or_discard_a_can_draft() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "can-config-approval-native";
    for command in ["config_reset", "config_discard"] {
        let request = json!({"command":command,"clientId":client,"gatewayId":"stm32:missing","moduleId":"missing"});
        let external = manager.mcp_request(request.clone());
        assert!(
            external["error"]
                .as_str()
                .unwrap()
                .contains("desktop approval"),
            "{external}"
        );
        manager.mcp_authorize_client(client, true);
        let registered = manager.request(request.clone());
        assert!(
            registered["error"]
                .as_str()
                .unwrap()
                .contains("desktop approval"),
            "{registered}"
        );
        let mut desktop = request;
        desktop["clientId"] = json!("can-desktop-native");
        let trusted = manager.request(desktop);
        assert!(
            !trusted["error"]
                .as_str()
                .unwrap()
                .contains("desktop approval"),
            "{trusted}"
        );
    }
}
