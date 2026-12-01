use super::{
    loopback::{Completed, Outcome, RESOURCE},
    oidc,
};
use crate::mcp::provider_http;
use reqwest::{header, Response, StatusCode};
use serde::{Deserialize, Deserializer};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

pub(super) const TOKEN_URL: &str = "https://auth.openai.com/api/accounts/oauth/token";
pub(super) const KEYS_URL: &str = "https://auth.openai.com/.well-known/jwks.json";
const TIMEOUT: Duration = Duration::from_secs(20);
const BODY_LIMIT: usize = 64 * 1024;
const UNAVAILABLE: &str = "Could not reach ChatGPT sign-in. Try reconnecting.";
const INVALID: &str = "ChatGPT returned an invalid token response. Reconnect and try again.";
const EXPIRED_CODE: &str =
    "The ChatGPT authorization code expired or was used. Start sign-in again.";
const MISSING_PLAN: &str = "ChatGPT did not grant plan access. Reconnect and approve plan access.";
pub(super) const CANCELLED: &str = "ChatGPT sign-in was cancelled.";

// Native-only, with no serialization or debug formatting of token values.
pub(super) struct Session {
    pub(super) identity: oidc::Identity,
    pub(super) client_id: String,
    pub(super) access_token: Zeroizing<String>,
    pub(super) refresh_token: Zeroizing<String>,
    pub(super) id_token: Zeroizing<String>,
    pub(super) expires_at: u64,
    pub(super) scope: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    #[serde(deserialize_with = "secret")]
    access_token: Zeroizing<String>,
    #[serde(deserialize_with = "secret")]
    refresh_token: Zeroizing<String>,
    #[serde(deserialize_with = "secret")]
    id_token: Zeroizing<String>,
    token_type: String,
    expires_in: u64,
    scope: String,
}

#[derive(Deserialize)]
struct OAuthError {
    error: String,
}

fn secret<'de, D: Deserializer<'de>>(value: D) -> Result<Zeroizing<String>, D::Error> {
    String::deserialize(value).map(Zeroizing::new)
}

pub(super) async fn redeem_openai(
    completed: Completed,
    selected_subject: Option<&str>,
    cancellation: &CancellationToken,
) -> Result<Session, &'static str> {
    redeem(
        [TOKEN_URL, KEYS_URL],
        completed,
        selected_subject,
        cancellation,
    )
    .await
}

async fn redeem(
    endpoints: [&str; 2],
    completed: Completed,
    selected_subject: Option<&str>,
    cancellation: &CancellationToken,
) -> Result<Session, &'static str> {
    tokio::select! {
        biased;
        _ = cancellation.cancelled() => Err(CANCELLED),
        result = tokio::time::timeout(TIMEOUT, exchange(endpoints, completed, selected_subject)) =>
            result.map_err(|_| UNAVAILABLE)?,
    }
}

async fn exchange(
    [token_url, keys_url]: [&str; 2],
    completed: Completed,
    selected_subject: Option<&str>,
) -> Result<Session, &'static str> {
    let Outcome::Granted(code) = completed.outcome else {
        return Err(INVALID);
    };
    let client = provider_http::client(TIMEOUT).map_err(|_| UNAVAILABLE)?;
    let response = client
        .post(token_url)
        .header(header::ACCEPT, "application/json")
        .form(&[
            ("grant_type", "authorization_code"),
            ("client_id", &completed.client_id),
            ("code", code.as_str()),
            ("code_verifier", completed.verifier.as_str()),
            ("redirect_uri", completed.callback_uri.as_str()),
            ("resource", RESOURCE),
        ])
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?;
    drop(code);
    drop(completed.verifier);
    let status = response.status();
    if status != StatusCode::OK {
        return Err(exchange_error(response, status).await);
    }
    let tokens: TokenResponse =
        serde_json::from_slice(&body(response).await?).map_err(|_| INVALID)?;
    let now = unix_seconds()?;
    let expires_at = tokens.validate(now)?;
    let keys = client
        .get(keys_url)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| UNAVAILABLE)?;
    if keys.status() != StatusCode::OK {
        return Err(UNAVAILABLE);
    }
    let keys = body(keys).await?;
    let identity = oidc::verify(
        &tokens.id_token,
        &keys,
        &completed.client_id,
        &completed.nonce,
        selected_subject,
        unix_seconds()?,
    )?;
    Ok(Session {
        identity,
        client_id: completed.client_id,
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        id_token: tokens.id_token,
        expires_at,
        scope: tokens.scope,
    })
}

impl TokenResponse {
    fn validate(&self, now: u64) -> Result<u64, &'static str> {
        validate_tokens(
            &self.token_type,
            self.expires_in,
            &self.scope,
            [&*self.access_token, &*self.refresh_token, &*self.id_token],
            now,
        )
    }
}

fn validate_tokens<'a>(
    token_type: &str,
    expires_in: u64,
    scope: &str,
    tokens: impl IntoIterator<Item = &'a String>,
    now: u64,
) -> Result<u64, &'static str> {
    if !token_type.eq_ignore_ascii_case("bearer")
        || expires_in == 0
        || tokens
            .into_iter()
            .any(|token| token.is_empty() || !token.bytes().all(|byte| byte.is_ascii_graphic()))
    {
        return Err(INVALID);
    }
    let granted = scope.split_ascii_whitespace();
    if !["chatgpt.tokens.use.direct", "resource.invoke"]
        .into_iter()
        .all(|scope| granted.clone().any(|item| item == scope))
    {
        return Err(MISSING_PLAN);
    }
    if !["openid", "offline_access"]
        .into_iter()
        .all(|scope| granted.clone().any(|item| item == scope))
    {
        return Err(INVALID);
    }
    now.checked_add(expires_in).ok_or(INVALID)
}

fn unix_seconds() -> Result<u64, &'static str> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_secs())
        .map_err(|_| INVALID)
}

async fn exchange_error(response: Response, status: StatusCode) -> &'static str {
    if status == StatusCode::BAD_REQUEST {
        if let Ok(bytes) = body(response).await {
            if let Ok(error) = serde_json::from_slice::<OAuthError>(&bytes) {
                if error.error == "invalid_grant" {
                    return EXPIRED_CODE;
                }
            }
        }
    }
    UNAVAILABLE
}

async fn body(mut response: Response) -> Result<Zeroizing<Vec<u8>>, &'static str> {
    if response
        .content_length()
        .is_some_and(|len| len > BODY_LIMIT as u64)
    {
        return Err(INVALID);
    }
    // Reserve the bounded capacity so growth cannot leave a partial credential buffer behind.
    let mut bytes = Zeroizing::new(Vec::with_capacity(BODY_LIMIT));
    while let Some(chunk) = response.chunk().await.map_err(|_| UNAVAILABLE)? {
        if chunk.len() > BODY_LIMIT - bytes.len() {
            return Err(INVALID);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(any(test, debug_assertions))]
#[path = "exchange_fixture.rs"]
pub(super) mod fixture;

#[cfg(test)]
#[path = "exchange_tests.rs"]
mod tests;

#[path = "exchange_refresh.rs"]
pub(super) mod refresh;
