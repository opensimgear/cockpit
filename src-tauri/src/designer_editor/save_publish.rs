//! Bounds and reconciles the native publication transport used by designer Save.
use serde_json::Value;

const MAX_UPLOAD: usize = 13 * 1024 * 1024;
const MAX_CHUNK: usize = 8192;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Status,
    Begin,
    Upload,
    Commit,
    Done,
    Aborted,
}

pub(super) struct SavePublication {
    publication: Value,
    expected_host_token: String,
    expected_size: Option<usize>,
    received: Vec<u8>,
    upload_id: Option<String>,
    phase: Phase,
    selection: Option<Value>,
}

impl SavePublication {
    pub(super) fn new(publication: Value, expected_host_token: String) -> Self {
        Self {
            publication,
            expected_host_token,
            expected_size: None,
            received: Vec::new(),
            upload_id: None,
            phase: Phase::Status,
            selection: None,
        }
    }

    fn exact_fields(payload: &Value, fields: &[&str]) -> Result<(), String> {
        if payload.as_object().is_none_or(|object| {
            object.len() != fields.len() || fields.iter().any(|key| !object.contains_key(*key))
        }) {
            return Err("Unexpected publication command fields.".into());
        }
        Ok(())
    }

    fn expected_size(&self) -> usize {
        self.expected_size
            .expect("admitted publication upload size")
    }

    fn validate_uploaded_bytes(&self, bytes: &[u8]) -> Result<(), String> {
        let mut uploaded: Value =
            serde_json::from_slice(bytes).map_err(|_| "Uploaded publication is not valid JSON.")?;
        let object = uploaded
            .as_object_mut()
            .filter(|object| {
                object.len() == 3
                    && object.contains_key("canonicalDocument")
                    && object.contains_key("publicationHash")
                    && object.contains_key("assets")
            })
            .ok_or("Uploaded publication fields do not match the saved revision.")?;
        let canonical_document = object
            .remove("canonicalDocument")
            .and_then(|value| value.as_str().map(str::to_owned))
            .ok_or("Uploaded canonical document is invalid.")?;
        let document: Value = serde_json::from_str(&canonical_document)
            .map_err(|_| "Uploaded canonical document is invalid.")?;
        if document != self.publication["document"]
            || uploaded["publicationHash"] != self.publication["publicationHash"]
            || uploaded["assets"] != self.publication["assets"]
        {
            return Err("Uploaded publication differs from the saved revision.".into());
        }
        Ok(())
    }

    fn validate_selection(&self, selection: &Value) -> Result<(), String> {
        let object = selection
            .as_object()
            .filter(|object| {
                (object.len() == 1 || object.len() == 2)
                    && object.contains_key("expectedHostToken")
                    && object
                        .keys()
                        .all(|key| matches!(key.as_str(), "expectedHostToken" | "companionIds"))
            })
            .ok_or("Invalid saved publication selection.")?;
        if object["expectedHostToken"].as_str() != Some(self.expected_host_token.as_str()) {
            return Err("Companion assignments changed. Refresh before saving.".into());
        }
        if let Some(ids) = object.get("companionIds") {
            let ids = ids
                .as_array()
                .filter(|ids| ids.len() <= 32)
                .ok_or("Invalid selected companions.")?;
            let mut seen = std::collections::BTreeSet::new();
            for id in ids {
                let id = id
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() <= 64)
                    .ok_or("Invalid selected companion ID.")?;
                if !seen.insert(id) {
                    return Err("Selected companions must be unique.".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn admit(&self, command: &str, payload: &Value) -> Result<(), String> {
        match (self.phase, command) {
            (Phase::Status, "companion_status") => Self::exact_fields(payload, &[]),
            (Phase::Begin, "companion_publish_begin") => {
                Self::exact_fields(payload, &["size"])?;
                let size = usize::try_from(
                    payload["size"]
                        .as_u64()
                        .ok_or("Invalid publication upload size.")?,
                )
                .map_err(|_| "Invalid publication upload size.")?;
                if size == 0 || size > MAX_UPLOAD {
                    return Err("Publication upload size is outside the native limits.".into());
                }
                Ok(())
            }
            (Phase::Upload, "companion_publish_chunk") => {
                Self::exact_fields(payload, &["uploadId", "offset", "bytes"])?;
                if payload["uploadId"].as_str() != self.upload_id.as_deref() {
                    return Err("Publication upload ID changed.".into());
                }
                let offset = payload["offset"]
                    .as_u64()
                    .ok_or("Invalid publication chunk offset.")?;
                let bytes = payload["bytes"]
                    .as_array()
                    .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_CHUNK)
                    .ok_or("Publication chunks contain 1–8192 bytes.")?;
                if offset != self.received.len() as u64
                    || self.received.len().saturating_add(bytes.len()) > self.expected_size()
                    || bytes
                        .iter()
                        .any(|byte| byte.as_u64().is_none_or(|byte| byte > 255))
                {
                    return Err("Publication chunk offset or length is invalid.".into());
                }
                Ok(())
            }
            (Phase::Commit, "companion_publish_commit") => {
                if payload.get("saveAsLatest").is_some() {
                    Self::exact_fields(payload, &["uploadId", "saveAsLatest", "selection"])?;
                } else {
                    Self::exact_fields(payload, &["uploadId", "selection"])?;
                }
                if payload["uploadId"].as_str() != self.upload_id.as_deref()
                    || payload
                        .get("saveAsLatest")
                        .is_some_and(|value| value != true)
                    || self.received.len() != self.expected_size()
                {
                    return Err(
                        "Publication is incomplete or does not save the selected revision.".into(),
                    );
                }
                self.validate_selection(&payload["selection"])
            }
            (Phase::Upload | Phase::Commit, "companion_publish_abort") => {
                Self::exact_fields(payload, &["uploadId"])?;
                if payload["uploadId"].as_str() != self.upload_id.as_deref() {
                    return Err("Publication upload ID changed.".into());
                }
                Ok(())
            }
            _ => Err("Command is outside the saved publication flow.".into()),
        }
    }

    pub(super) fn record(
        &mut self,
        command: &str,
        payload: &Value,
        result: &Value,
    ) -> Result<(), String> {
        self.admit(command, payload)?;
        match (self.phase, command) {
            (Phase::Status, "companion_status") => {
                if result["host"]["snapshotToken"].as_str()
                    != Some(self.expected_host_token.as_str())
                {
                    return Err("Companion assignments changed. Refresh before saving.".into());
                }
                self.phase = Phase::Begin;
            }
            (Phase::Begin, "companion_publish_begin") => {
                let id = result["uploadId"]
                    .as_str()
                    .filter(|id| !id.is_empty() && id.len() <= 36)
                    .ok_or("Native publication upload did not return an upload ID.")?;
                self.upload_id = Some(id.to_owned());
                self.expected_size = payload["size"].as_u64().map(|size| size as usize);
                self.phase = Phase::Upload;
            }
            (Phase::Upload, "companion_publish_chunk") => {
                let chunk = payload["bytes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|byte| byte.as_u64().unwrap() as u8)
                    .collect::<Vec<_>>();
                let next_len = self.received.len() + chunk.len();
                if result["received"].as_u64() != Some(next_len as u64) {
                    return Err(
                        "Native publication upload acknowledged an unexpected offset.".into(),
                    );
                }
                if next_len == self.expected_size() {
                    let mut candidate = self.received.clone();
                    candidate.extend_from_slice(&chunk);
                    self.validate_uploaded_bytes(&candidate)?;
                    self.phase = Phase::Commit;
                }
                self.received.extend_from_slice(&chunk);
            }
            (Phase::Commit, "companion_publish_commit") => {
                if result["selectionCommitted"] != true
                    || result["panelSaved"]["publicationHash"]
                        != self.publication["publicationHash"]
                {
                    return Err(
                        "Native host did not acknowledge the saved publication and selection."
                            .into(),
                    );
                }
                self.selection = Some(result.clone());
                self.phase = Phase::Done;
            }
            (Phase::Upload | Phase::Commit, "companion_publish_abort") => {
                self.phase = Phase::Aborted;
            }
            _ => return Err("Command is outside the saved publication flow.".into()),
        }
        Ok(())
    }

    pub(super) fn selection(&self) -> Option<&Value> {
        if self.phase == Phase::Done {
            self.selection.as_ref()
        } else {
            None
        }
    }
}

#[cfg(test)]
#[path = "save_publish/tests.rs"]
mod tests;
