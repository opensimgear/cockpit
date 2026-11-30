use super::*;

impl GatewayManager {
    /// Preview uses the exact pure plan used by preparation, without staging artwork.
    pub(crate) fn mcp_discovery_approval_preview(&self,request:&Value,authorization:&McpAuthorization)->Result<Option<(u64,usize,String,Vec<String>)>,String> {
        if request["command"]!="game_discovery_apply" || request["clientId"].as_str()!=Some(authorization.client.as_str())
            || authorization.epoch.is_none() || request.get("expectedRevision").is_some() || request.get("expectedPlan").is_some() {
            return Err("MCP approval does not authorize this discovery preview.".into());
        }
        {
            let _profile=self.profile_admission.read().unwrap_or_else(|p|p.into_inner());
            let _game=self.game_admission.read().unwrap_or_else(|p|p.into_inner());
            if self.closed.load(Ordering::Acquire) {return Err("Cockpit gateway manager has closed.".into());}
            self.check_mcp_authorization(Some(authorization))?;
            self.guard_game_registration(request)?;
        }
        // Filesystem revalidation cannot delay Stop behind manager admission.
        self.games.discovery_approval_preview(request)
    }

    pub(crate) fn mcp_approved_discovery_apply(&self,request:Value,mut authorization:McpAuthorization)->Value {
        if request["command"]!="game_discovery_apply" || request["clientId"].as_str()!=Some(authorization.client.as_str()) || authorization.epoch.is_none() {
            return self.error("MCP approval does not authorize this command or client.",None);
        }
        if request["expectedRevision"].as_u64().is_none() || !request["expectedPlan"].as_str().is_some_and(|plan|plan.len()==64&&plan.bytes().all(|byte|byte.is_ascii_hexdigit())) {
            return self.error("Provide the exact observed game library revision and discovery plan.",None);
        }
        authorization.approved_discovery_apply=true;
        self.request_checked(request,None,true,Some(authorization))
    }

    #[cfg(test)]
    pub(crate) fn stage_mcp_test_discovery(&self,candidates:Vec<crate::game_library::Candidate>)->Value {
        self.games.stage_test_discovery(candidates)
    }
}

#[cfg(test)]
#[path="discovery_approval_tests.rs"]
mod tests;
