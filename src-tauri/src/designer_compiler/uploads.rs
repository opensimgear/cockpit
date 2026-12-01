//! Bounded in-memory staging for large designer compiler inputs.
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

const MAX_UPLOAD_BYTES: usize = 8 * 1024 * 1024;
const MAX_RESERVED_BYTES: usize = 24 * 1024 * 1024;
const MAX_OWNER_UPLOADS: usize = 2;
const MAX_UPLOADS: usize = 8;
const MAX_CHUNKS: usize = 1024;
const MAX_CHUNK_BYTES: usize = 48 * 1024;
const MAX_ENCODED_CHUNK_BYTES: usize = MAX_CHUNK_BYTES.div_ceil(3) * 4;
const TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Default)]
pub(crate) struct Uploads {
    inner: Mutex<Vec<Upload>>,
}

struct Upload {
    id: String,
    owner: String,
    length: usize,
    hash: String,
    bytes: Vec<u8>,
    chunks: Vec<(usize, usize)>,
    created: Instant,
}

impl Uploads {
    fn lock(&self) -> MutexGuard<'_, Vec<Upload>> {
        self.inner.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn prune(uploads: &mut Vec<Upload>) {
        uploads.retain(|upload| upload.created.elapsed() < TTL);
    }

    pub(crate) fn begin(&self, owner: &str, length: usize, hash: &str) -> Result<Value, String> {
        if owner.is_empty() || length == 0 || length > MAX_UPLOAD_BYTES {
            return Err("Compiler upload length is outside the supported range.".into());
        }
        if !valid_hash(hash) {
            return Err("Provide a canonical lowercase SHA-256 hash.".into());
        }
        let mut uploads = self.lock();
        Self::prune(&mut uploads);
        let reserved: usize = uploads.iter().map(|upload| upload.length).sum();
        let owned = uploads
            .iter()
            .filter(|upload| upload.owner == owner)
            .count();
        if owned >= MAX_OWNER_UPLOADS
            || uploads.len() >= MAX_UPLOADS
            || reserved.saturating_add(length) > MAX_RESERVED_BYTES
        {
            return Err("Compiler upload capacity is occupied.".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        uploads.push(Upload {
            id: id.clone(),
            owner: owner.to_owned(),
            length,
            hash: hash.to_owned(),
            bytes: Vec::with_capacity(length),
            chunks: Vec::new(),
            created: Instant::now(),
        });
        Ok(json!({"uploadId":id,"offset":0}))
    }

    pub(crate) fn append(
        &self,
        owner: &str,
        id: &str,
        offset: usize,
        base64: &str,
    ) -> Result<Value, String> {
        if base64.len() > MAX_ENCODED_CHUNK_BYTES {
            return Err("Compiler upload chunk must contain at most 48 KiB.".into());
        }
        let bytes = STANDARD
            .decode(base64)
            .map_err(|_| "Compiler upload chunk is not valid base64.")?;
        if bytes.is_empty() || bytes.len() > MAX_CHUNK_BYTES {
            return Err("Compiler upload chunk must contain 1 to 48 KiB.".into());
        }
        let mut uploads = self.lock();
        Self::prune(&mut uploads);
        let upload = uploads
            .iter_mut()
            .find(|upload| upload.id == id && upload.owner == owner)
            .ok_or("Compiler upload was not found or has expired.")?;
        if offset < upload.bytes.len() {
            let end = offset
                .checked_add(bytes.len())
                .ok_or("Compiler upload offset is out of range.")?;
            let exact_chunk = upload.chunks.iter().any(|(chunk_offset, chunk_length)| {
                *chunk_offset == offset && *chunk_length == bytes.len()
            });
            if !exact_chunk || end > upload.bytes.len() || upload.bytes[offset..end] != bytes {
                return Err("Compiler upload replay does not match the retained bytes.".into());
            }
            return Ok(
                json!({"uploadId":id,"offset":upload.bytes.len(),"complete":upload.bytes.len() == upload.length}),
            );
        }
        if offset != upload.bytes.len() {
            return Err("Compiler upload offset does not match the retained bytes.".into());
        }
        if upload.chunks.len() >= MAX_CHUNKS {
            return Err("Compiler upload exceeded its 1024-chunk budget.".into());
        }
        let end = offset
            .checked_add(bytes.len())
            .ok_or("Compiler upload offset is out of range.")?;
        if end > upload.length {
            return Err("Compiler upload chunk exceeds its declared length.".into());
        }
        upload.bytes.extend_from_slice(&bytes);
        upload.chunks.push((offset, bytes.len()));
        let complete = end == upload.length;
        if complete && format!("sha256:{:x}", Sha256::digest(&upload.bytes)) != upload.hash {
            uploads.retain(|entry| entry.id != id);
            return Err("Compiler upload SHA-256 does not match its declared hash.".into());
        }
        Ok(json!({"uploadId":id,"offset":end,"complete":complete}))
    }

    pub(crate) fn read(&self, owner: &str, id: &str) -> Result<Value, String> {
        let mut uploads = self.lock();
        Self::prune(&mut uploads);
        let upload = uploads
            .iter()
            .find(|upload| upload.id == id && upload.owner == owner)
            .ok_or("Compiler upload was not found or has expired.")?;
        if upload.bytes.len() != upload.length {
            return Err("Compiler upload is not complete.".into());
        }
        serde_json::from_slice(&upload.bytes)
            .map_err(|_| "Compiler upload does not contain valid JSON.".into())
    }

    pub(crate) fn retire_owner(&self, owner: &str) {
        self.lock().retain(|upload| upload.owner != owner);
    }
    pub(crate) fn clear(&self) {
        self.lock().clear();
    }
}

fn valid_hash(hash: &str) -> bool {
    let Some(value) = hash.strip_prefix("sha256:") else {
        return false;
    };
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[cfg(test)]
#[path = "uploads/tests.rs"]
mod tests;
