use super::*;
use osg_companion_service::{CompanionSelectionApproval, PublicationUpload};

impl Runtime {
    fn selection_upload(&self, request: &Value, consume: bool) -> Result<(PublicationUpload, Instant), String> {
        let payload = &request["companion"];
        if request["command"] != "companion_publish_commit"
            || payload["saveAsLatest"] != true
            || payload["selection"].get("companionIds").is_none()
        {
            return Err("Selections require saving the panel head.".into());
        }
        let mut slot = self.upload.lock().unwrap_or_else(|p| p.into_inner());
        Upload::check_expiry(&mut slot, Instant::now())?;
        let upload = slot.as_ref().filter(|u| {
            request["clientId"].as_str() == Some(u.owner.as_str())
                && payload["uploadId"].as_str() == Some(u.id.as_str())
        }).ok_or("Panel upload changed or does not belong to this operator.")?;
        if upload.bytes.len() != upload.expected {
            return Err("Panel upload is incomplete.".into());
        }
        let parsed = serde_json::from_slice(&upload.bytes).map_err(|_| "Invalid panel upload JSON.")?;
        let expires = upload.started + UPLOAD_TTL;
        if consume {
            slot.take();
        }
        Ok((parsed, expires))
    }

    pub(crate) fn external_selection_preview(
        &self, request: &Value,
    ) -> Result<Option<(CompanionSelectionApproval, Instant)>, String> {
        let (upload, expires) = self.selection_upload(request, false)?;
        let review = self.services()?.hub.publication_selection_preview(upload, &request["companion"]["selection"])?;
        Ok(review.map(|review| (review, expires)))
    }

    pub(crate) fn commit_external_selection(
        &self, request: &Value, proof: Option<&CompanionSelectionApproval>,
        authorize: impl Fn() -> Result<(), String>,
    ) -> Result<Value, String> {
        let (upload, expires) = self.selection_upload(request, true)?;
        let services = self.services()?;
        let _cache = services.panel_cache.lock().unwrap_or_else(|p| p.into_inner());
        let published = services.hub.publish_external_selection(upload, &request["companion"]["selection"], proof, || {
            if Instant::now() >= expires {
                return Err("Panel upload expired. Start a fresh upload.".into());
            }
            authorize()
        })?;
        self.start_saved_listener(services);
        Ok(publication_result(published, self.status(services)))
    }
}
