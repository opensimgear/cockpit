use super::*;

impl Registry {
    pub(crate) fn forget_preview(&self, id: &str) -> Result<Value, String> {
        let source = self.sources.get(id).ok_or("Unknown remembered controller.")?;
        if source.online {
            return Err("Disconnect the controller before forgetting it.".into());
        }
        let bytes = serde_json::to_vec(&(&self.session, &source.saved, source.online, source.generation))
            .map_err(|_| "Cannot encode controller forget evidence.")?;
        Ok(json!({"source":{"id":source.saved.id,"name":source.saved.name,"role":source.saved.role,
            "online":source.online,"generation":source.generation.to_string()},
            "expectedInventoryHash":format!("sha256:{:x}", Sha256::digest(bytes))}))
    }

    pub(crate) fn check_forget(&self, id: &str, expected: &Value) -> Result<(), String> {
        if self.forget_preview(id).is_ok_and(|preview| expected.is_string() && preview["expectedInventoryHash"] == *expected) {
            return Ok(());
        }
        Err("Controller forget evidence changed. Inspect the current controller before trying again.".into())
    }

    pub(crate) fn forget_receipt(&self, id: &str) -> Result<Value, String> {
        if self.sources.contains_key(id) {
            return Err(format!("{} The controller reconnected while its removal was being saved.",
                crate::CONTROLLER_FORGET_OUTCOME_UNCERTAIN));
        }
        Ok(self.list(0))
    }
}
