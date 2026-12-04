use super::super::{GatewayManager, McpAuthorization};
use crate::stm32::workspace::RenewalAdmission;
use std::sync::{Arc, atomic::Ordering};

impl GatewayManager {
    pub(in crate::gateways) fn workspace_renewal_admission(
        &self,
        authorization: Option<McpAuthorization>,
    ) -> Option<RenewalAdmission> {
        let authorization = authorization?;
        let clients = self.mcp_clients.clone();
        let closed = self.closed.clone();
        Some(Arc::new(move |renew| {
            // Renewal never waits for profile takeover. The registry alone
            // serializes the actual timestamp update with retirement/restore.
            let _authority = Self::lock_mcp_registry(&clients, Some(&authorization))?;
            if closed.load(Ordering::Acquire) {
                return Err("Cockpit is stopped for restore.".into());
            }
            renew()
        }))
    }
}
