use super::*;
use osg_companion_service::CompanionAssignmentChange;

impl Runtime {
    fn validate_assignment_panel(
        &self,
        hub: &osg_companion_service::Hub,
        plan: &CompanionAssignmentChange,
    ) -> Result<(), String> {
        let (Some(companion), Some(publication), Some(client)) = (
            plan.companion_id(),
            plan.publication_hash(),
            plan.target_client(),
        ) else {
            return Ok(());
        };
        let firmware = if client["kind"] == "esp32" {
            let directory = self.metadata(false)?.directory.as_path();
            crate::companion_settings::firmware(directory)?.1[companion].clone()
        } else {
            Value::Null
        };
        validate_target_panel(hub, publication, client, &firmware)
    }

    pub(crate) fn companion_assignment_preview(
        &self,
        request: &Value,
    ) -> Result<CompanionAssignmentChange, String> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err("Companion service is stopped.".into());
        }
        let hub = self.profile_metadata()?;
        let plan = hub.companion_assignment_preview(request)?;
        self.validate_assignment_panel(&hub, &plan)?;
        Ok(plan)
    }

    pub(crate) fn companion_assignment_admitted(
        &self,
        plan: &CompanionAssignmentChange,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err("Companion service is stopped.".into());
        }
        let hub = self.profile_metadata()?;
        self.validate_assignment_panel(&hub, plan)?;
        let receipt = hub.companion_assignment_admitted(plan, || {
            if self.stopped.load(Ordering::SeqCst) {
                return Err("Companion service is stopped.".into());
            }
            admit()
        })?;
        // The assignment receipt represents the durable mutation. A later
        // inventory read may fail without hiding that commit from the caller.
        let mut state = self.inventory(false).unwrap_or_else(
            |error| json!({"companionAssignmentChange":receipt.clone(),"statusError":error}),
        );
        state["companionAssignmentChange"] = receipt;
        Ok(state)
    }
}
