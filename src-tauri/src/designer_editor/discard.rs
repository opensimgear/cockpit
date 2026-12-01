use super::*;
use crate::gateways::McpAuthorization;

impl EditorBridge {
    pub(crate) fn discard_preview<G>(
        &self,
        owner: &str,
        session: &str,
        revision: u64,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Option<&'static str>, String> {
        let session = canonical_id(&json!({"sessionId":session}), "sessionId")?;
        self.discard_preview_with(owner, session, revision, authorize, |editor| {
            self.sample(Some(editor), false)
        })
    }

    fn discard_preview_with<G>(
        &self,
        owner: &str,
        session: Uuid,
        revision: u64,
        authorize: impl FnOnce() -> Result<G, String>,
        sample: impl FnOnce(Uuid) -> Result<(u64, Snapshot), String>,
    ) -> Result<Option<&'static str>, String> {
        let editor = self.lock().owned(owner, session, Instant::now())?.editor_id;
        let (page, snapshot) = sample(editor)?;
        let _authorized = authorize()?;
        let mut state = self.lock();
        if state.stopped || state.page != page || state.open.is_some() || state.edit.is_some() || state.save.is_some() {
            return Err("The designer changed or is handling another editor operation.".into());
        }
        state.owned(owner, session, Instant::now())?;
        if snapshot.editor_id != editor || snapshot.editor_revision != revision {
            return Err("The designer editor revision changed. Inspect it again.".into());
        }
        if snapshot.busy {
            return Err("The designer is busy. Inspect it again before discarding.".into());
        }
        Ok(snapshot.dirty.then_some(match snapshot.kind {
            Kind::Panel => "Panel draft",
            Kind::Widget => "Widget draft",
        }))
    }

    pub(crate) fn discard_request<G>(
        &self,
        owner: &str,
        request: &Value,
        authorization: McpAuthorization,
        approved_dirty: bool,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let mut data = self.desktop_edit_request(
            owner,
            request,
            authorization,
            Some(approved_dirty),
            authorize,
        )?;
        data["discarded"] = json!(true);
        Ok(data)
    }
}

#[cfg(test)]
mod tests;
