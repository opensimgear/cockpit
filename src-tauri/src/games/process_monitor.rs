use super::*;

#[derive(PartialEq, Eq)]
pub(crate) struct ProcessMonitorTarget {
    pub(crate) integration: String,
    pub(crate) process: crate::game_discovery::ProcessIdentity,
}

impl GamesRuntime {
    pub(super) fn process_monitor_request(&self, request: &Value) -> Result<(), String> {
        if !known(request, &["command", "clientId", "gameId"]) {
            return Err("Unknown process monitoring field.".into());
        }
        let id = game_id(&request["gameId"])?;
        let cancel = request["command"] == "game_process_monitor_cancel";
        if cancel {
            let integration = self.process_monitor_integration(id)?;
            crate::xplane::permissions::cancel(&integration);
            return Ok(());
        }
        let target = self.process_monitor_target(id)?;
        crate::xplane::permissions::enable(&target.integration, target.process)
    }

    fn process_monitor_integration(&self, id: &str) -> Result<String, String> {
        let game = self
            .inner
            .settings
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .catalogue
            .iter()
            .find(|game| game["id"] == id)
            .cloned()
            .ok_or("Choose a registered game.")?;
        crate::game_discovery::integration_binding(&game)
            .filter(|integration| crate::xplane::permissions::supports(integration))
            .map(str::to_owned)
            .ok_or_else(|| "Choose a supported game for process notification permission.".into())
    }

    pub(crate) fn process_monitor_target(&self, id: &str) -> Result<ProcessMonitorTarget, String> {
        self.inner.guard_installation_metadata()?;
        let integration = self.process_monitor_integration(id)?;
        let process = match self.try_observed_desktop_process(id)? {
            crate::game_activation::CurrentProcessObservation::Observed(Some(process)) => process,
            _ => return Err("Start the selected game and wait for its process to be observed before allowing monitoring.".into()),
        };
        Ok(ProcessMonitorTarget {
            integration,
            process,
        })
    }
}

#[cfg(test)]
#[path = "process_monitor_tests.rs"]
mod tests;
