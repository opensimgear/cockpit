use super::*;
use osg_companion_service::PairingApproval;

impl Runtime {
    pub(crate) fn pairing_approval_preview(
        &self, request_id: &str, companion_id: &str,
    ) -> Result<PairingApproval, String> {
        self.profile_metadata()?.pairing_approval_preview(request_id, companion_id)
    }

    pub(crate) fn pairing_approve_admitted(
        &self, plan: &PairingApproval, admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err("Companion service is stopped.".into());
        }
        let approved = self.profile_metadata()?.pairing_approve_admitted(plan, || {
            if self.stopped.load(Ordering::SeqCst) {
                return Err("Companion service is stopped.".into());
            }
            admit()
        })?;
        // The credential is already durable. A later inventory read must not
        // turn that native success into an apparent approval failure.
        Ok(self.inventory(false).unwrap_or_else(|error| {
            json!({"pairingApproval":approved,"statusError":error})
        }))
    }
}
