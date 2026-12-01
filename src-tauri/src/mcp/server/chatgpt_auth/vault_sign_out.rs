use super::*;
use crate::mcp::provider_http;
use reqwest::{header, StatusCode};
use std::time::Duration;

const REVOCATION_URL: &str = "https://auth.openai.com/api/accounts/oauth/revoke";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(3);
const RETRY_DELAY: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_millis(150),
    Duration::from_millis(450),
];

#[derive(Debug, PartialEq, Eq)]
pub(in crate::mcp::chatgpt_auth) enum SignOut {
    Confirmed,
    Unconfirmed,
    AlreadySignedOut,
}

impl Vault {
    pub(in crate::mcp::chatgpt_auth) async fn sign_out_openai(
        &self,
        client: &str,
        subject: &str,
        authorization: Uuid,
    ) -> Result<SignOut, &'static str> {
        self.sign_out(REVOCATION_URL, client, subject, authorization)
            .await
    }

    pub(in crate::mcp::chatgpt_auth) async fn sign_out(
        &self,
        endpoint: &str,
        client: &str,
        subject: &str,
        authorization: Uuid,
    ) -> Result<SignOut, &'static str> {
        let vault = self.clone();
        let endpoint = endpoint.to_owned();
        let client = client.to_owned();
        let subject = subject.to_owned();
        tokio::spawn(async move {
            let worker = vault.clone();
            let prepared = tokio::task::spawn_blocking(move || {
                let path = worker.path(&client, &subject);
                let lock = worker.lock(&path)?;
                let Some(mut record) = worker.read(&path, &client, &subject)? else {
                    return Ok(Err(SignOut::AlreadySignedOut));
                };
                if record.authorization != authorization {
                    return Err(CHANGED);
                }
                if record.refresh_token.is_empty()
                    && record.access_token.is_empty()
                    && record.id_token.is_empty()
                {
                    return Ok(Err(if record.revocation_unconfirmed {
                        SignOut::Unconfirmed
                    } else {
                        SignOut::AlreadySignedOut
                    }));
                }
                let could_have_rotated = record.renewal_pending;
                let refresh_token = std::mem::take(&mut record.refresh_token);
                // Retire local authority durably before contacting the provider. On process loss,
                // the account remains signed out and remote revocation remains unconfirmed.
                record.clear_credentials();
                record.revision = Uuid::new_v4();
                record.revocation_unconfirmed = true;
                worker.persist(&path, &record, &CancellationToken::new())?;
                Ok(Ok((path, lock, record, refresh_token, could_have_rotated)))
            })
            .await
            .map_err(|_| UNAVAILABLE)??;
            let (path, lock, mut record, refresh_token, could_have_rotated) = match prepared {
                Ok(prepared) => prepared,
                Err(outcome) => return Ok(outcome),
            };
            let confirmed = !refresh_token.is_empty()
                && revoke(&endpoint, &record.client_id, &refresh_token).await;
            drop(refresh_token);
            if !confirmed || could_have_rotated {
                return Ok(SignOut::Unconfirmed);
            }
            tokio::task::spawn_blocking(move || {
                let _lock = lock;
                record.revocation_unconfirmed = false;
                vault.persist(&path, &record, &CancellationToken::new())?;
                Ok(SignOut::Confirmed)
            })
            .await
            .map_err(|_| UNAVAILABLE)?
        })
        .await
        .map_err(|_| UNAVAILABLE)?
    }
}

async fn revoke(endpoint: &str, client_id: &str, refresh_token: &str) -> bool {
    let Ok(client) = provider_http::client(REQUEST_TIMEOUT) else {
        return false;
    };
    for delay in RETRY_DELAY {
        tokio::time::sleep(delay).await;
        let response = client
            .post(endpoint)
            .timeout(REQUEST_TIMEOUT)
            .header(header::ACCEPT, "application/json")
            .form(&[
                ("token", refresh_token),
                ("token_type_hint", "refresh_token"),
                ("client_id", client_id),
            ])
            .send()
            .await;
        match response {
            Ok(response) if response.status() == StatusCode::OK => return true,
            Ok(response) if !response.status().is_server_error() => return false,
            _ => {}
        }
    }
    false
}
