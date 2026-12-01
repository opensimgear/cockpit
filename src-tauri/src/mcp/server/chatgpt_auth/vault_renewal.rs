use super::*;
use crate::mcp::chatgpt_auth::exchange::{
    refresh::{self, Failed, Stored},
    KEYS_URL, TOKEN_URL,
};
use zeroize::Zeroize;

const RECONNECT: &str = "ChatGPT needs you to reconnect this account.";
const UNCERTAIN: &str = "Cockpit could not confirm ChatGPT token rotation. Reconnect this account.";
const RETRY: &str = "ChatGPT could not refresh this session yet. Try again shortly.";
const CLIENT: &str =
    "ChatGPT rejected the client registration. Check the registration before reconnecting.";

impl Vault {
    pub(in crate::mcp::chatgpt_auth) async fn refresh_openai(
        &self,
        client: &str,
        subject: &str,
        expected: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<Uuid, &'static str> {
        self.refresh(
            [TOKEN_URL, KEYS_URL],
            client,
            subject,
            expected,
            cancellation,
        )
        .await
    }

    pub(in crate::mcp::chatgpt_auth) async fn refresh(
        &self,
        endpoints: [&str; 2],
        client: &str,
        subject: &str,
        expected: Uuid,
        cancellation: &CancellationToken,
    ) -> Result<Uuid, &'static str> {
        let vault = self.clone();
        let endpoints = endpoints.map(str::to_owned);
        let client = client.to_owned();
        let subject = subject.to_owned();
        let cancellation = cancellation.clone();
        // Once the request has started, keep the worker alive to reconcile one-use rotation.
        // The account lock covers the request and its committed replacement.
        tokio::spawn(async move {
            let worker = vault.clone();
            let token = cancellation.clone();
            let (path, lock, mut record) = tokio::task::spawn_blocking(move || {
                if token.is_cancelled() {
                    return Err(CANCELLED);
                }
                let path = worker.path(&client, &subject);
                let lock = worker.lock(&path)?;
                let mut record = worker.read(&path, &client, &subject)?.ok_or(RECONNECT)?;
                if record.revision != expected {
                    return Err(CHANGED);
                }
                if record.renewal_pending {
                    return Err(UNCERTAIN);
                }
                if record.refresh_token.is_empty() {
                    return Err(RECONNECT);
                }
                record.renewal_pending = true;
                worker.persist(&path, &record, &token)?;
                Ok((path, lock, record))
            })
            .await
            .map_err(|_| UNAVAILABLE)??;

            let result = if cancellation.is_cancelled() {
                None
            } else {
                Some(
                    refresh::request(
                        [&endpoints[0], &endpoints[1]],
                        Stored {
                            client: &record.client_id,
                            subject: &record.subject,
                            original_id_token: &record.id_token,
                            refresh_token: &record.refresh_token,
                            scope: &record.scope,
                        },
                    )
                    .await,
                )
            };
            let stopped = cancellation.is_cancelled();
            tokio::task::spawn_blocking(move || {
                let _lock = lock;
                record.renewal_pending = false;
                let outcome = match result {
                    Some(Ok(grant)) => {
                        record.revision = Uuid::new_v4();
                        record.access_token = grant.access_token;
                        record.refresh_token = grant.refresh_token;
                        record.expires_at = grant.expires_at;
                        record.scope = grant.scope;
                        if stopped {
                            Err(CANCELLED)
                        } else {
                            Ok(record.revision)
                        }
                    }
                    Some(Err(Failed::Unusable)) => {
                        record.revision = Uuid::new_v4();
                        record.access_token.zeroize();
                        record.refresh_token.zeroize();
                        record.id_token.zeroize();
                        record.expires_at = 0;
                        Err(RECONNECT)
                    }
                    Some(Err(Failed::InvalidClient)) => Err(CLIENT),
                    Some(Err(Failed::Retryable)) => Err(RETRY),
                    Some(Err(Failed::Uncertain(_))) => {
                        // Keep the encrypted original for recovery, but never resend an ambiguous one-use grant.
                        return Err(UNCERTAIN);
                    }
                    None => Err(CANCELLED),
                };
                vault.persist(&path, &record, &CancellationToken::new())?;
                outcome
            })
            .await
            .map_err(|_| UNAVAILABLE)?
        })
        .await
        .map_err(|_| UNAVAILABLE)?
    }
}
