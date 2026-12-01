use super::*;

pub(in crate::mcp::chatgpt_auth) struct Grant {
    pub(in crate::mcp::chatgpt_auth) access_token: Zeroizing<String>,
    pub(in crate::mcp::chatgpt_auth) refresh_token: Zeroizing<String>,
    pub(in crate::mcp::chatgpt_auth) expires_at: u64,
    pub(in crate::mcp::chatgpt_auth) scope: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::mcp::chatgpt_auth) enum Failed {
    Retryable,
    InvalidClient,
    Unusable,
    Uncertain(&'static str),
}

#[derive(Deserialize)]
struct RenewalResponse {
    #[serde(deserialize_with = "secret")]
    access_token: Zeroizing<String>,
    #[serde(deserialize_with = "secret")]
    refresh_token: Zeroizing<String>,
    #[serde(default, deserialize_with = "optional_secret")]
    id_token: Option<Zeroizing<String>>,
    scope: Option<String>,
    token_type: String,
    expires_in: u64,
}

fn optional_secret<'de, D: Deserializer<'de>>(
    value: D,
) -> Result<Option<Zeroizing<String>>, D::Error> {
    Option::<String>::deserialize(value).map(|value| value.map(Zeroizing::new))
}

pub(in crate::mcp::chatgpt_auth) struct Stored<'a> {
    pub(in crate::mcp::chatgpt_auth) client: &'a str,
    pub(in crate::mcp::chatgpt_auth) subject: &'a str,
    pub(in crate::mcp::chatgpt_auth) original_id_token: &'a str,
    pub(in crate::mcp::chatgpt_auth) refresh_token: &'a str,
    pub(in crate::mcp::chatgpt_auth) scope: &'a str,
}

pub(in crate::mcp::chatgpt_auth) async fn request(
    endpoints: [&str; 2],
    stored: Stored<'_>,
) -> Result<Grant, Failed> {
    tokio::time::timeout(TIMEOUT, renew(endpoints, stored))
        .await
        .map_err(|_| Failed::Uncertain(UNAVAILABLE))?
}

async fn renew([token_url, keys_url]: [&str; 2], stored: Stored<'_>) -> Result<Grant, Failed> {
    let client = provider_http::client(TIMEOUT).map_err(|_| Failed::Retryable)?;
    let response = client
        .post(token_url)
        .header(header::ACCEPT, "application/json")
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", stored.client),
            ("refresh_token", stored.refresh_token),
            ("resource", RESOURCE),
        ])
        .send()
        .await
        .map_err(|_| Failed::Uncertain(UNAVAILABLE))?;
    if response.status() != StatusCode::OK {
        return Err(classify(response).await);
    }
    let tokens: RenewalResponse =
        serde_json::from_slice(&body(response).await.map_err(Failed::Uncertain)?)
            .map_err(|_| Failed::Uncertain(INVALID))?;
    let scope = tokens.scope.unwrap_or_else(|| stored.scope.to_owned());
    if tokens.refresh_token.as_str() == stored.refresh_token
        || scope.split_ascii_whitespace().any(|scope| {
            !stored
                .scope
                .split_ascii_whitespace()
                .any(|old| old == scope)
        })
    {
        return Err(Failed::Uncertain(INVALID));
    }
    let expires_at = validate_tokens(
        &tokens.token_type,
        tokens.expires_in,
        &scope,
        [&*tokens.access_token, &*tokens.refresh_token]
            .into_iter()
            .chain(tokens.id_token.as_deref()),
        unix_seconds().map_err(Failed::Uncertain)?,
    )
    .map_err(Failed::Uncertain)?;
    if let Some(id_token) = tokens.id_token {
        let keys = client
            .get(keys_url)
            .header(header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| Failed::Uncertain(UNAVAILABLE))?;
        if keys.status() != StatusCode::OK {
            return Err(Failed::Uncertain(UNAVAILABLE));
        }
        oidc::verify_refreshed(
            &id_token,
            stored.original_id_token,
            &body(keys).await.map_err(Failed::Uncertain)?,
            stored.client,
            stored.subject,
            unix_seconds().map_err(Failed::Uncertain)?,
        )
        .map_err(Failed::Uncertain)?;
    }
    Ok(Grant {
        access_token: tokens.access_token,
        refresh_token: tokens.refresh_token,
        scope,
        expires_at,
    })
}

async fn classify(response: Response) -> Failed {
    if matches!(
        response.status(),
        StatusCode::BAD_REQUEST | StatusCode::UNAUTHORIZED
    ) {
        if let Ok(bytes) = body(response).await {
            if let Ok(error) = serde_json::from_slice::<OAuthError>(&bytes) {
                return match error.error.as_str() {
                    "invalid_grant"
                    | "invalid_refresh_token"
                    | "token_expired"
                    | "refresh_token_expired"
                    | "refresh_token_invalidated"
                    | "refresh_token_reused" => Failed::Unusable,
                    "invalid_client" => Failed::InvalidClient,
                    _ => Failed::Uncertain(UNAVAILABLE),
                };
            }
        }
    } else if response.status() == StatusCode::TOO_MANY_REQUESTS {
        return Failed::Retryable;
    }
    Failed::Uncertain(UNAVAILABLE)
}
