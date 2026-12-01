use super::*;

impl Registry {
    pub(super) fn reassignment_pair(&self, remembered: &str, observed: &str) -> Result<(&Source, &Source), String> {
        let previous = self.sources.get(remembered).ok_or("Unknown remembered controller.")?;
        let next = self.sources.get(observed).ok_or("Unknown observed controller.")?;
        if remembered == observed || previous.online || !next.online
            || !previous.saved.identity.compatible(&next.saved.identity)
        {
            return Err("Reassignment requires an offline identity and a compatible connected controller.".into());
        }
        Ok((previous, next))
    }

    pub(crate) fn reassignment_preview(&self, remembered: &str, observed: &str) -> Result<Value, String> {
        let (previous, next) = self.reassignment_pair(remembered, observed)?;
        let bytes = serde_json::to_vec(&(
            &self.session,
            (&previous.saved, previous.online, previous.generation),
            (&next.saved, next.online, next.generation),
        )).map_err(|_| "Cannot encode controller reassignment evidence.")?;
        let public = |source: &Source| json!({
            "id":source.saved.id,"name":source.saved.name,"role":source.saved.role,
            "online":source.online,"generation":source.generation.to_string(),
        });
        Ok(json!({"source":public(previous),"observed":public(next),
            "expectedInventoryHash":format!("sha256:{:x}", Sha256::digest(bytes))}))
    }

    pub(crate) fn check_reassignment(&self, remembered: &str, observed: &str, expected: &Value) -> Result<(), String> {
        let current = self.reassignment_preview(remembered, observed);
        if current.is_ok_and(|preview| expected.is_string() && preview["expectedInventoryHash"] == *expected) {
            return Ok(());
        }
        Err("Controller reassignment evidence changed. Inspect the current controller pair before trying again.".into())
    }
}
