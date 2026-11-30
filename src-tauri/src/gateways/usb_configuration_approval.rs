use super::*;
use crate::{
    module_usb::{UsbConfigurationApproval, UsbRouteToken},
    module_usb_fleet::SlotSnapshot,
    profile_session::RunOwner,
};

impl GatewayManager {
    pub(crate) fn mcp_usb_configuration_preview(
        &self,
        key: &str,
        route: UsbRouteToken,
        reset: bool,
        owner: &Option<RunOwner>,
        authorization: &McpAuthorization,
    ) -> Result<UsbConfigurationApproval, String> {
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
            self.check_usb_reset_route(&self.module_usb.snapshots(), &route.module_id)?;
        }
        self.module_usb
            .prepare_configuration_approval(key, route, &authorization.client, reset)
    }

    pub(crate) fn mcp_approved_usb_configuration(
        self: &Arc<Self>,
        plan: &UsbConfigurationApproval,
        owner: &Option<RunOwner>,
        authorization: McpAuthorization,
    ) -> Value {
        let result = (|| -> Result<Value, String> {
            if plan.requester() != authorization.client.as_str() {
                return Err(
                    "MCP authorization does not match the original USB setup requester.".into(),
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
            let manager = Arc::downgrade(self);
            let module_id = plan.route().module_id.clone();
            let reset = plan.reset();
            self.module_usb.apply_configuration_approval(
                plan,
                Arc::new(move |usb| {
                    let manager = manager
                        .upgrade()
                        .ok_or("Cockpit closed before USB setup admission.")?;
                    if reset {
                        manager.check_usb_reset_route(usb, &module_id)?;
                    }
                    manager.check_mcp_authorization(Some(&authorization))
                }),
            )
        })();
        match result {
            Ok(state) => json!({"ok":true,"state":{"moduleUsb":state}}),
            Err(error) => self.error(&error, None),
        }
    }

    pub(super) fn check_module_configuration_authority(
        &self,
        owner: &Option<RunOwner>,
        authorization: &McpAuthorization,
    ) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) || authorization.epoch.is_none() {
            return Err("Module configuration approval requires an active Cockpit and registered MCP authorization.".into());
        }
        self.check_mcp_authorization(Some(authorization))?;
        let session = self
            .profile_session
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        session.check_expected_owner(owner)?;
        session.guard_request("claim")
    }

    fn check_usb_reset_route(&self, usb: &[SlotSnapshot], module_id: &str) -> Result<(), String> {
        crate::module_configuration_routes::evaluate(usb, &self.cached_gateways(), module_id)
            .map(|_| ())
    }
}

#[cfg(test)]
#[test]
fn generic_mcp_routes_cannot_reset_or_discard_a_usb_draft() {
    let manager = GatewayManager::mcp_test_manager();
    let client = "usb-config-approval-native";
    for command in ["module_usb_config_reset", "module_usb_config_discard"] {
        let request = json!({"command":command,"clientId":client,"key":"missing"});
        let external = manager.mcp_request(request.clone());
        assert!(
            external["error"]
                .as_str()
                .unwrap()
                .contains("desktop approval"),
            "{external}"
        );
        manager.mcp_authorize_client(client, true);
        let registered = manager.request(request);
        assert!(
            registered["error"]
                .as_str()
                .unwrap()
                .contains("desktop approval"),
            "{registered}"
        );
        let trusted = manager
            .request(json!({"command":command,"clientId":"usb-desktop-native","key":"missing"}));
        assert!(
            !trusted["error"]
                .as_str()
                .unwrap()
                .contains("desktop approval"),
            "{trusted}"
        );
    }
}
