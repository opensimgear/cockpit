use super::*;

impl Server {
    pub(super) fn check_admin_deadline(expires: Option<std::time::Instant>) -> Result<(), String> {
        if expires.is_some_and(|expires| std::time::Instant::now() >= expires) {
            return Err("MCP approval expired before settings commit.".into());
        }
        Ok(())
    }
    pub(super) fn check_admin_approval(
        &self,
        state: &State,
        approval: Option<(&Caller, std::time::Instant)>,
    ) -> Result<(), String> {
        if !self.manager.mcp_runtime_open() {
            return Err("Cockpit is stopped for restore. Restart before changing MCP settings.".into());
        }
        let Some((caller, expires)) = approval else { return Ok(()); };
        Self::check_admin_deadline(Some(expires))?;
        if !state.permits(caller, true) {
            return Err("MCP approval authorization changed before settings commit.".into());
        }
        Ok(())
    }

    pub(super) fn save_settings(
        &self,
        state: &mut State,
        settings: crate::mcp_credentials::Settings,
        approval: Option<(&Caller, std::time::Instant)>,
    ) -> Result<(), String> {
        // Hold native admission through persistence, then release it before
        // listener and credential updates acquire profile admission for writes.
        let _admission = self.manager.mcp_settings_admission()?;
        state.store.save_admitted(settings, || {
            Self::check_admin_deadline(approval.map(|(_, expires)| expires))
        })
    }
    pub(super) fn refresh_credentials(&self,state:&mut State)->Result<(),String>{
        let previous=state.store.settings.clone();let was_error=state.store.error.is_some();
        let previous_revision = state.store.revision;
        let active_before=!was_error && !state.closed && previous.enabled && state.listener.as_ref().is_some_and(|listener|listener.port==previous.port);
        if let Err(error)=state.store.refresh(){
            state.approved_token = None;
            if !was_error {for credential in &previous.credentials {self.native_authorization(&credential.id,false);}}
            state.error=Some(error.clone());
            if let Some(run) = state.assistant_run.as_ref().filter(|run| run.owner().is_some()).cloned() {
                state.assistant_run = None;
                self.retire_run(run, false);
            }
            self.publish_settings(state);
            return Err(error);
        }
        state.prune_approved_token();
        let settings=&state.store.settings;
        let active=!state.closed && settings.enabled && state.listener.as_ref().is_some_and(|listener|listener.port==settings.port);
        for credential in &previous.credentials {
            let unchanged=settings.credentials.iter().any(|next|next.id==credential.id && next.hash==credential.hash && next.scope==credential.scope);
            if active_before && (!active || !unchanged) {self.native_authorization(&credential.id,false);}
        }
        for credential in &settings.credentials {
            let unchanged=previous.credentials.iter().any(|old|old.id==credential.id && old.hash==credential.hash && old.scope==credential.scope);
            if active && (!active_before || !unchanged) {self.native_authorization(&credential.id,true);}
        }
        if !settings.enabled || state.listener.as_ref().is_some_and(|listener|listener.port!=settings.port) {
            if let Some(listener)=state.listener.take(){listener.cancellation.cancel();state.generation=state.generation.wrapping_add(1);}
        }
        if was_error {state.error=None;}
        self.retire_revoked_external_run(state);
        if was_error || previous_revision != state.store.revision || previous != state.store.settings {
            self.publish_settings(state);
        }
        Ok(())
    }
    pub(super) fn native_authorization(&self, id: &str, authorized: bool) {
        let client = mcp_tools::native_client(&format!("mcp-{id}"));
        if !authorized {
            self.manager.observations.close_client(&client);
            self.tools.retire_approvals(&format!("mcp-{id}"));
            self.dismiss_approval_review(&format!("mcp-{id}"), None);
        }
        self.manager.mcp_authorize_client(&client, authorized);
    }
    pub(super) fn authenticate(&self, token: &str, generation: u64) -> Option<Principal> {
        if token.len() > 256 {
            return None;
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if self.refresh_credentials(&mut state).is_err(){return None;}
        if state.closed
            || !state.store.settings.enabled
            || !state
                .listener
                .as_ref()
                .is_some_and(|l| l.generation == generation)
        {
            return None;
        }
        state
            .store
            .settings
            .credentials
            .iter()
            .find(|c| crate::mcp_credentials::matches(token, &c.hash))
            .map(|c| Principal {
                id: c.id.clone(),
                scope: c.scope.clone(),
                generation,
                credential_hash:c.hash.clone(),
            })
    }
    pub(super) fn authorized(&self, principal: &Principal, mutate: bool) -> bool {
        self.caller_authorized(&Caller::Http(principal.clone()), mutate)
    }

    pub(super) fn caller_authorized(&self, caller: &Caller, mutate: bool) -> bool {
        if matches!(caller, Caller::Assistant(_)) && !self.manager.mcp_runtime_open() {
            return false;
        }
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        if (matches!(caller, Caller::Http(_)) || matches!(caller, Caller::Assistant(run) if run.owner().is_some()))
            && self.refresh_credentials(&mut state).is_err() {
            return false;
        }
        state.permits(caller, mutate)
    }
}
