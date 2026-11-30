use super::*;
use osg_companion_service::CompanionPrune;

impl Runtime {
    pub(crate) fn companion_prune_preview(&self, request: &Value) -> Result<CompanionPrune, String> {
        self.prune_hub()?.companion_prune_preview(&native_request(request))
    }

    pub(crate) fn companion_prune_admitted(
        &self,
        plan: &CompanionPrune,
        request: &Value,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        let hub = self.prune_hub()?;
        let _cache = self.services.get().and_then(|services| services.as_ref().ok())
            .map(|services| services.panel_cache.lock().unwrap_or_else(|p| p.into_inner()));
        hub.companion_prune_admitted(plan, &native_request(request), || {
            self.check_prune_available()?;
            admit()
        })
    }

    pub(crate) fn companion_prune_state(&self, receipt: Value) -> Value {
        let mut state = self.inventory(false).unwrap_or_else(|error| json!({"statusError":error}));
        state["companionPrune"] = receipt;
        state
    }

    fn check_prune_available(&self) -> Result<(), String> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err("Companion service is stopped.".into());
        }
        Ok(())
    }

    fn prune_hub(&self) -> Result<&Hub, String> {
        self.existing_metadata()?
            .map(|metadata| &metadata.hub)
            .ok_or_else(|| "Companion host snapshot changed or is unavailable. Refresh before pruning.".into())
    }
}

fn native_request(request: &Value) -> Value {
    json!({"command":request["command"],"clientId":request["clientId"],
        "expectedHostToken":request["companion"]["expectedHostToken"],
        "panelIds":request["companion"]["panelIds"],"hashes":request["companion"]["hashes"]})
}
