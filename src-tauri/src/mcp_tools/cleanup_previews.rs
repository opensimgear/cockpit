use super::{digest, failure, Value};
use serde_json::json;
use std::time::{Duration, Instant};

const PREVIEW_LIFETIME: Duration = Duration::from_secs(5 * 60);
const MAX_PREVIEWS: usize = 64;
const MAX_PREVIEWS_PER_CLIENT: usize = 8;
const MAX_TARGETS: usize = 64;
const MAX_PREVIEW_BYTES: usize = 512 * 1024;
const MAX_TOTAL_BYTES: usize = 4 * 1024 * 1024;

struct Preview {
    id: String,
    hash: String,
    client: String,
    targets: Value,
    created: Instant,
    bytes: usize,
}

/// Short-lived, bounded, client-scoped evidence for a later approved cleanup.
/// A preview is never authority by itself; apply must revalidate native state.
#[derive(Default)]
pub(crate) struct Book {
    previews: Vec<Preview>,
}

impl Book {
    pub(crate) fn insert(
        &mut self,
        client: &str,
        targets: Value,
        now: Instant,
    ) -> Result<Value, Value> {
        if client.is_empty() || client.len() > 256 {
            return Err(failure(
                "invalid_client",
                "The cleanup preview requester is invalid.",
                false,
            ));
        }
        let Some(items) = targets.as_array() else {
            return Err(failure(
                "invalid_arguments",
                "Cleanup preview targets must be an ordered array.",
                false,
            ));
        };
        if !(1..=MAX_TARGETS).contains(&items.len()) {
            return Err(failure(
                "invalid_arguments",
                "A cleanup preview requires one to 64 targets.",
                false,
            ));
        }
        let bytes = targets.to_string().len();
        if bytes > MAX_PREVIEW_BYTES {
            return Err(failure(
                "capacity",
                "The cleanup preview exceeds its memory budget.",
                false,
            ));
        }

        self.expire(now);
        let client_count = self
            .previews
            .iter()
            .filter(|preview| preview.client == client)
            .count();
        let total_bytes = self
            .previews
            .iter()
            .map(|preview| preview.bytes)
            .sum::<usize>();
        if client_count >= MAX_PREVIEWS_PER_CLIENT
            || self.previews.len() >= MAX_PREVIEWS
            || total_bytes.saturating_add(bytes) > MAX_TOTAL_BYTES
        {
            return Err(failure("capacity", "Cleanup preview capacity is full. Let an existing preview expire before creating another.", false));
        }

        let id = uuid::Uuid::new_v4().to_string();
        let hash = format!("sha256:{}", digest(&json!([client, id, targets])));
        self.previews.push(Preview {
            id: id.clone(),
            hash: hash.clone(),
            client: client.into(),
            targets,
            created: now,
            bytes,
        });
        let mut reply = self.lookup(client, &id, &hash, now)?;
        for target in reply["targets"]
            .as_array_mut()
            .expect("stored cleanup targets")
        {
            if let Some(evidence) = target.get_mut("evidence") {
                crate::gateways::strip_gateway_cleanup_proof(evidence);
            }
        }
        Ok(reply)
    }

    /// Look up without consuming: an exact retry can enter the operation ledger,
    /// and a second target can reuse the same preview only if its hash matches.
    pub(crate) fn lookup(
        &mut self,
        client: &str,
        id: &str,
        hash: &str,
        now: Instant,
    ) -> Result<Value, Value> {
        self.lookup_with_expiry(client, id, hash, now)
            .map(|(data, _)| data)
    }

    pub(crate) fn lookup_with_expiry(
        &mut self,
        client: &str,
        id: &str,
        hash: &str,
        now: Instant,
    ) -> Result<(Value, Instant), Value> {
        self.expire(now);
        let Some(preview) = self.previews.iter().find(|preview| preview.id == id) else {
            return Err(failure(
                "preview_expired",
                "The cleanup preview expired or is unavailable. Preview the current devices again.",
                false,
            ));
        };
        if preview.client != client {
            return Err(failure(
                "access_denied",
                "The cleanup preview belongs to another requester.",
                false,
            ));
        }
        if preview.hash != hash {
            return Err(failure("resource_changed", "The cleanup preview fingerprint does not match. Preview the current devices again.", false));
        }
        let expires = preview.created + PREVIEW_LIFETIME;
        Ok((
            json!({"previewId":preview.id,"previewHash":preview.hash,
            "expiresInSeconds":expires.saturating_duration_since(now).as_secs(),"targets":preview.targets}),
            expires,
        ))
    }

    fn expire(&mut self, now: Instant) {
        self.previews
            .retain(|preview| now.saturating_duration_since(preview.created) < PREVIEW_LIFETIME);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_cleanup_preview_hides_full_gateway_proof_but_retains_it_for_approval() {
        let roster = (0..32)
            .map(|id| {
                json!({
                    "moduleId":format!("{id:032x}"),"fingerprint":format!("sha256:{id:064x}"),
                })
            })
            .collect::<Vec<_>>();
        let targets = (0..64).map(|id| json!({"id":format!("gateway-module:target-{id}"),
            "evidence":{"expectedRosterHash":format!("sha256:{id:064x}"),"batchContextHash":"gateway-session",
                "batchTargetHash":"configuration","batchRoster":roster}
        })).collect::<Vec<_>>();
        let mut book = Book::default();
        let now = Instant::now();
        let public = book.insert("cleanup-client", json!(targets), now).unwrap();
        assert_eq!(public["targets"].as_array().unwrap().len(), 64);
        assert_eq!(
            public["targets"][0]["evidence"]["expectedRosterHash"],
            targets[0]["evidence"]["expectedRosterHash"]
        );
        assert!(public["targets"][0]["evidence"]
            .get("batchRoster")
            .is_none());
        assert!(public["targets"][0]["evidence"]
            .get("batchContextHash")
            .is_none());
        assert!(public["targets"][0]["evidence"]
            .get("batchTargetHash")
            .is_none());
        let retained = book
            .lookup(
                "cleanup-client",
                public["previewId"].as_str().unwrap(),
                public["previewHash"].as_str().unwrap(),
                now,
            )
            .unwrap();
        assert_eq!(retained["targets"], json!(targets));
    }

    #[test]
    fn preview_is_ordered_non_consuming_client_scoped_and_expires() {
        let start = Instant::now();
        let mut book = Book::default();
        let targets = json!([{"id":"gateway:first","order":0},{"id":"gateway:second","order":1}]);
        let preview = book.insert("client-one", targets.clone(), start).unwrap();
        assert_eq!(preview["targets"], targets);
        assert_eq!(preview["expiresInSeconds"], 300);
        assert!(uuid::Uuid::parse_str(preview["previewId"].as_str().unwrap()).is_ok());

        let mut lookup = || {
            book.lookup(
                "client-one",
                preview["previewId"].as_str().unwrap(),
                preview["previewHash"].as_str().unwrap(),
                start + Duration::from_secs(1),
            )
        };
        assert_eq!(lookup().unwrap()["targets"], targets);
        assert_eq!(
            lookup().unwrap()["targets"],
            targets,
            "lookup must not consume the preview"
        );
        assert_eq!(
            book.lookup(
                "client-two",
                preview["previewId"].as_str().unwrap(),
                preview["previewHash"].as_str().unwrap(),
                start
            )
            .unwrap_err()["error"]["code"],
            "access_denied"
        );
        assert_eq!(
            book.lookup(
                "client-one",
                preview["previewId"].as_str().unwrap(),
                "sha256:wrong",
                start
            )
            .unwrap_err()["error"]["code"],
            "resource_changed"
        );
        assert_eq!(
            book.lookup(
                "client-one",
                preview["previewId"].as_str().unwrap(),
                preview["previewHash"].as_str().unwrap(),
                start + PREVIEW_LIFETIME
            )
            .unwrap_err()["error"]["code"],
            "preview_expired"
        );
    }

    #[test]
    fn per_client_and_global_limits_bound_preview_memory() {
        let start = Instant::now();
        let mut book = Book::default();
        for _ in 0..MAX_PREVIEWS_PER_CLIENT {
            book.insert("busy-client", json!([{"id":"one"}]), start)
                .unwrap();
        }
        assert_eq!(
            book.insert("busy-client", json!([{"id":"one"}]), start)
                .unwrap_err()["error"]["code"],
            "capacity"
        );
        for index in 0..MAX_PREVIEWS - MAX_PREVIEWS_PER_CLIENT {
            book.insert(&format!("client-{index}"), json!([{"id":"one"}]), start)
                .unwrap();
        }
        assert_eq!(book.previews.len(), MAX_PREVIEWS);
        assert_eq!(
            book.insert("last-client", json!([{"id":"one"}]), start)
                .unwrap_err()["error"]["code"],
            "capacity"
        );
    }
}
