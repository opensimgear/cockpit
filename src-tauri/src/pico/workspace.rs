//! Workspace hooks share the selected adapter's committed cache, including
//! selection changes. Passive readers never take the CDC selection mutex.
use super::*;
use std::collections::BTreeMap;
impl PicoService {
    pub(crate) fn watch_workspace(&self, wake: Arc<osg_streams::NativeWake>) { self.workspace.watch(wake); }
    pub(crate) fn workspace_snapshot(&self) -> (Arc<Value>, BTreeMap<String, String>) { self.workspace.visible_snapshot() }
    pub(crate) fn set_workspace_owned(&self, owned: bool) { self.workspace.set_owned(owned); }
    pub(crate) fn renew_workspace_client(&self, client: &str, admission: Option<crate::stm32::workspace::RenewalAdmission>) -> Result<Vec<String>, String> {
        if self.closed.load(Ordering::Acquire) { return Err(CLOSED.into()); }
        if !identifier(client, 16, 80) { return Err("Invalid workspace client identity.".into()); }
        let selected = match self.selected.try_lock() {
            Ok(selected) => selected,
            Err(std::sync::TryLockError::Poisoned(poison)) => poison.into_inner(),
            Err(std::sync::TryLockError::WouldBlock) => return Err("The Pico gateway is busy. Wait for the current operation to finish.".into()),
        };
        match selected.as_ref() {
            Some(service) => service.renew_workspace_client(client, admission),
            None => Ok(vec![]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn workspace_facade_validates_and_delegates() {
        let service = PicoService::with_factory(Box::new(NativeFactory));
        service.watch_workspace(Arc::new(osg_streams::NativeWake::default()));
        let (state, owners) = service.workspace_snapshot();
        assert_eq!(state["backend"], "pico");
        assert!(owners.is_empty());
        service.set_workspace_owned(false);
        service.set_workspace_owned(true);

        let client = "pico-workspace-client-0001";
        assert!(service.renew_workspace_client("short", None).is_err());
        assert_eq!(service.renew_workspace_client(client, None).unwrap(), Vec::<String>::new());
        {
            let _selected = service.selected.lock().unwrap_or_else(|p| p.into_inner());
            assert!(service.renew_workspace_client(client, None).unwrap_err().contains("busy"));
        }

        let selected = crate::stm32::Stm32Service::pico_debug_with_workspace(
            Box::new(NativeFactory),
            service.endpoint_activity.clone(),
            service.workspace.clone(),
        );
        *service.selected.lock().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(selected));
        assert_eq!(service.renew_workspace_client(client, None).unwrap(), Vec::<String>::new());

        service.shutdown();
        assert!(service.renew_workspace_client(client, None).is_err());
    }
}
