use super::*;

impl GatewayManager {
    pub(crate) fn mcp_tag_approval_preview(&self,request:&Value,authorization:&McpAuthorization)->Result<Option<(u64,usize,usize,Vec<String>)>,String> {
        if request["command"]!="game_tag_definitions_save" || request["clientId"].as_str()!=Some(authorization.client.as_str())
            || authorization.epoch.is_none() || request.get("expectedRevision").is_some() {
            return Err("MCP approval does not authorize this tag preview.".into());
        }
        {
            let _profile=self.profile_admission.read().unwrap_or_else(|p|p.into_inner());
            let _game=self.game_admission.read().unwrap_or_else(|p|p.into_inner());
            if self.closed.load(Ordering::Acquire) {return Err("Cockpit gateway manager has closed.".into());}
            self.check_mcp_authorization(Some(authorization))?;
            self.guard_game_registration(request)?;
        }
        self.games.tag_approval_preview(request)
    }

    pub(crate) fn mcp_approved_tag_definitions(&self,request:Value,mut authorization:McpAuthorization)->Value {
        if request["command"]!="game_tag_definitions_save" || request["clientId"].as_str()!=Some(authorization.client.as_str()) || authorization.epoch.is_none() {
            return self.error("MCP approval does not authorize this command or client.",None);
        }
        if request["expectedRevision"].as_u64().is_none() {
            return self.error("Provide the exact observed game library revision.",None);
        }
        authorization.approved_tag_removal=true;
        self.request_checked(request,None,true,Some(authorization))
    }
}

#[cfg(test)]
#[path="game_tag_approval_tests.rs"]
mod tests;
