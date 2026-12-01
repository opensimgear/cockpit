use super::*;

impl Draft {
    fn available(&self, id: &str, client: &str, now: Instant) -> bool {
        self.id == id
            && self.client == client
            && now.saturating_duration_since(self.created) < DRAFT_LIFETIME
    }
}

fn unavailable() -> Value {
    failure(
        "draft_expired",
        "The prepared draft is unavailable or expired. Prepare the current saved revision again.",
        false,
    )
}

impl Tools {
    pub(super) fn save_prepared(&self, args: &Value, client: &str) -> Result<Value, Value> {
        self.save_prepared_at(args, client, Instant::now())
    }

    pub(super) fn save_prepared_at(
        &self,
        args: &Value,
        client: &str,
        now: Instant,
    ) -> Result<Value, Value> {
        let id = text(args, "draftId")?;
        // Hold this draft alive through native save. Discard tests for an in-flight
        // reference under the registry lock, so it cannot acknowledge a racing save.
        let draft = self
            .drafts
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|draft| draft.available(&id, client, now))
            .cloned()
            .ok_or_else(unavailable)?;
        self.native("profile_draft_save", json!({
            "document":draft.document, "expectedRevision":draft.expected_revision, "assignments":draft.assignments,
        }), client, Some("profiles"))
    }

    pub(super) fn discard_prepared<Guard>(
        &self,
        args: &Value,
        client: &str,
        authorize: impl FnOnce() -> Result<Guard, String>,
    ) -> Result<Value, Value> {
        let id = text(args, "draftId")?;
        let _authorized = authorize().map_err(|error| failure("access_denied", &error, false))?;
        let mut drafts = self.drafts.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        let index = drafts
            .iter()
            .position(|draft| draft.available(&id, client, now))
            .ok_or_else(unavailable)?;
        if Arc::strong_count(&drafts[index]) > 1 {
            return Err(failure("draft_busy", "A Save has already started for this draft. Inspect its result before discarding with a fresh operation ID.", false));
        }
        drafts.remove(index);
        Ok(
            json!({"draftId":id,"discarded":true,"effects":{"saved":false,"selected":false,"applied":false}}),
        )
    }
}
