use super::*;

impl Runtime {
    pub(crate) fn revocation_preview(
        &self,
        companion_id: &str,
        expected_host_token: &str,
    ) -> Result<osg_companion_service::CompanionRevocation, String> {
        self.profile_metadata()?
            .companion_revocation_preview(companion_id, expected_host_token)
    }

    pub(crate) fn revoke_admitted(
        &self,
        plan: &osg_companion_service::CompanionRevocation,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        self.revoke_admitted_with_snapshot(plan, admit)
            .map(|(status, _)| status)
    }

    pub(crate) fn revoke_admitted_with_snapshot(
        &self,
        plan: &osg_companion_service::CompanionRevocation,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<(Value, String), String> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err("Companion service is stopped.".into());
        }
        let (receipt, successor) =
            self.profile_metadata()?
                .companion_revoke_admitted_with_snapshot(plan, || {
                    if self.stopped.load(Ordering::SeqCst) {
                        return Err("Companion service is stopped.".into());
                    }
                    admit()
                })?;
        // Revocation is durable before inventory enrichment. Keep the safe
        // receipt visible even when optional status/provider reads fail.
        let mut status = self
            .inventory(false)
            .unwrap_or_else(|error| json!({"companionRevocation":receipt.clone(),"statusError":error}));
        status["companionRevocation"] = receipt;
        Ok((status, successor))
    }
}
