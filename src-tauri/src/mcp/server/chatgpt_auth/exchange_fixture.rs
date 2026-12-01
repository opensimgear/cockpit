use super::*;
use axum::{
    extract::State,
    routing::{get, post},
    Form, Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tauri::Url;
use tokio::{net::TcpListener, task::JoinHandle};

const FIXTURE_CODE: &str = "cockpit-synthetic-authorization-code";
const WRONG_NONCE_CODE: &str = "cockpit-synthetic-wrong-nonce";
const MISSING_SCOPE_CODE: &str = "cockpit-synthetic-missing-plan-scope";
const CONFIRMED_SIGN_OUT_CODE: &str = "cockpit-synthetic-confirmed-sign-out";
const UNCONFIRMED_SIGN_OUT_CODE: &str = "cockpit-synthetic-unconfirmed-sign-out";
const ACCESS: &str = "synthetic-access-token";
const REFRESH: &str = "synthetic-refresh-token";
const SCOPES: &str = "openid offline_access resource.invoke chatgpt.tokens.use.direct";

#[derive(Clone)]
struct Issuer {
    challenge: String,
    client: String,
    redirect: String,
    nonce: String,
    refreshes: Arc<AtomicUsize>,
    revoke_unconfirmed: bool,
}

pub(in crate::mcp::chatgpt_auth) struct Server {
    address: String,
    task: JoinHandle<()>,
}

impl Server {
    pub(in crate::mcp::chatgpt_auth) async fn start(router: Router) -> Result<Self, &'static str> {
        let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| UNAVAILABLE)?;
        let address = format!("http://{}", listener.local_addr().map_err(|_| UNAVAILABLE)?);
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });
        Ok(Self { address, task })
    }

    pub(in crate::mcp::chatgpt_auth) fn endpoint(&self, route: &str) -> String {
        format!("{}{route}", self.address)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub(in crate::mcp::chatgpt_auth) async fn verify(
    completed: Completed,
    authorization: &Url,
    cancellation: &CancellationToken,
) -> Result<(Session, Server, bool), String> {
    let (sign_out, revoke_unconfirmed) = match &completed.outcome {
        Outcome::Granted(code) if code.as_str() == UNCONFIRMED_SIGN_OUT_CODE => (true, true),
        Outcome::Granted(code) if code.as_str() == CONFIRMED_SIGN_OUT_CODE => (true, false),
        _ => (false, false),
    };
    let request: BTreeMap<_, _> = authorization.query_pairs().collect();
    let value = |key| {
        request
            .get(key)
            .map(ToString::to_string)
            .ok_or("The ChatGPT fixture authorization request omitted a required field.")
    };
    let issuer = Issuer {
        challenge: value("code_challenge")?,
        client: value("client_id")?,
        redirect: value("redirect_uri")?,
        nonce: value("nonce")?,
        refreshes: Arc::new(AtomicUsize::new(0)),
        revoke_unconfirmed,
    };
    let router = Router::new()
        .route("/token", post(issue))
        .route("/revoke", post(revoke))
        .route("/keys", get(|| async { oidc::fixture::keys() }))
        .with_state(issuer);
    let server = Server::start(router).await?;
    let session = redeem(
        [&server.endpoint("/token"), &server.endpoint("/keys")],
        completed,
        Some(oidc::fixture::SUBJECT),
        cancellation,
    )
    .await?;
    if session.identity.subject != oidc::fixture::SUBJECT
        || session.identity.email.as_deref() != Some(oidc::fixture::EMAIL)
        || session.client_id != super::super::FIXTURE_CLIENT
        || session.access_token.as_str() != ACCESS
        || session.refresh_token.as_str() != REFRESH
        || session.id_token.is_empty()
        || session.expires_at <= unix_seconds()?
        || session.scope != SCOPES
    {
        return Err("The ChatGPT exchange fixture returned an unexpected session.".into());
    }
    Ok((session, server, sign_out))
}

async fn revoke(
    State(issuer): State<Issuer>,
    Form(form): Form<BTreeMap<String, String>>,
) -> StatusCode {
    let field = |key| form.get(key).map(String::as_str);
    if form.len() != 3
        || field("client_id") != Some(&issuer.client)
        || field("token_type_hint") != Some("refresh_token")
        || field("token") != Some("synthetic-refresh-token-second-rotation")
    {
        return StatusCode::UNPROCESSABLE_ENTITY;
    }
    if issuer.revoke_unconfirmed {
        StatusCode::BAD_REQUEST
    } else {
        StatusCode::OK
    }
}

async fn issue(
    State(issuer): State<Issuer>,
    Form(form): Form<BTreeMap<String, String>>,
) -> Result<Json<Value>, StatusCode> {
    let field = |key| form.get(key).map(String::as_str);
    if field("grant_type") == Some("refresh_token") {
        if form.len() != 4
            || field("client_id") != Some(&issuer.client)
            || field("resource") != Some(RESOURCE)
        {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        let attempt = issuer.refreshes.fetch_add(1, Ordering::SeqCst);
        let (expected, next) = match attempt {
            0 => (REFRESH, "synthetic-refresh-token-first-rotation"),
            1 => (
                "synthetic-refresh-token-first-rotation",
                "synthetic-refresh-token-second-rotation",
            ),
            _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
        };
        if field("refresh_token") != Some(expected) {
            return Err(StatusCode::UNPROCESSABLE_ENTITY);
        }
        return Ok(Json(
            json!({"access_token": "synthetic-rotated-access-token", "refresh_token": next,
            "token_type": "Bearer", "expires_in": 3600}),
        ));
    }
    let verifier = field("code_verifier").ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    if form.len() != 6
        || field("client_id") != Some(&issuer.client)
        || field("redirect_uri") != Some(&issuer.redirect)
        || field("resource") != Some(RESOURCE)
        || field("grant_type") != Some("authorization_code")
        || challenge != issuer.challenge
    {
        return Err(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (nonce, scope) = match field("code") {
        Some(FIXTURE_CODE | CONFIRMED_SIGN_OUT_CODE | UNCONFIRMED_SIGN_OUT_CODE) => {
            (&*issuer.nonce, SCOPES)
        }
        Some(WRONG_NONCE_CODE) => ("unrelated-fixture-nonce", SCOPES),
        Some(MISSING_SCOPE_CODE) => (&*issuer.nonce, "openid offline_access resource.invoke"),
        _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
    };
    let now = unix_seconds().map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut claims = oidc::fixture::claims(&issuer.client, nonce);
    claims["iat"] = json!(now);
    claims["exp"] = json!(now + 300);
    let token = oidc::fixture::sign(&oidc::fixture::header(), &claims);
    Ok(Json(json!({
        "access_token": ACCESS, "refresh_token": REFRESH, "id_token": token.as_str(),
        "token_type": "Bearer", "expires_in": 3600, "scope": scope,
    })))
}
