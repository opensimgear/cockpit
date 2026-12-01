use super::{fixture::Server, *};
use axum::{
    body::Body,
    response::Redirect,
    routing::{get, post},
    Router,
};
use serde_json::json;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

#[tokio::test]
async fn refresh_validates_a_replacement_identity_and_classifies_known_errors() {
    use super::refresh::{self, Failed, Stored};
    let now = unix_seconds().unwrap();
    let mut claims = oidc::fixture::claims("oaiapp_fixture", "fixture-nonce");
    claims["iat"] = json!(now);
    claims["exp"] = json!(now + 90);
    let original = oidc::fixture::sign(&oidc::fixture::header(), &claims);
    let saved = || Stored {
        client: "oaiapp_fixture",
        subject: oidc::fixture::SUBJECT,
        original_id_token: &original,
        refresh_token: "previous",
        scope: "offline_access openid resource.invoke chatgpt.tokens.use.direct",
    };
    let issue = |claims: &serde_json::Value| {
        let token = oidc::fixture::sign(&oidc::fixture::header(), claims);
        let payload = json!({"access_token":"access", "refresh_token":"new", "id_token":token.as_str(), "token_type":"Bearer", "expires_in":3600});
        Router::new()
            .route("/token", post(move || async move { axum::Json(payload) }))
            .route("/keys", get(|| async { oidc::fixture::keys() }))
    };
    let server = Server::start(issue(&claims)).await.unwrap();
    let grant = refresh::request(
        [&server.endpoint("/token"), &server.endpoint("/keys")],
        saved(),
    )
    .await
    .unwrap();
    assert_eq!(grant.refresh_token.as_str(), "new");
    claims["sub"] = json!("unlinked-account");
    let server = Server::start(issue(&claims)).await.unwrap();
    assert!(matches!(
        refresh::request(
            [&server.endpoint("/token"), &server.endpoint("/keys")],
            saved()
        )
        .await,
        Err(Failed::Uncertain(_))
    ));

    let server = Server::start(
        Router::new()
            .route("/limit", post(|| async { StatusCode::TOO_MANY_REQUESTS }))
            .route(
                "/client",
                post(|| async {
                    (
                        StatusCode::UNAUTHORIZED,
                        axum::Json(json!({"error":"invalid_client"})),
                    )
                }),
            ),
    )
    .await
    .unwrap();
    assert_eq!(
        refresh::request([&server.endpoint("/limit"), ""], saved())
            .await
            .err(),
        Some(Failed::Retryable)
    );
    assert_eq!(
        refresh::request([&server.endpoint("/client"), ""], saved())
            .await
            .err(),
        Some(Failed::InvalidClient)
    );
}

fn completed() -> Completed {
    Completed {
        client_id: "oaiapp_fixture".into(),
        callback_uri: tauri::Url::parse("http://127.0.0.1:53129/auth/callback").unwrap(),
        verifier: Zeroizing::new("fixture-verifier".into()),
        nonce: "fixture-nonce".into(),
        outcome: Outcome::Granted(Zeroizing::new("fixture-code".into())),
    }
}

async fn run(router: Router) -> Result<Session, &'static str> {
    let server = Server::start(router).await.unwrap();
    redeem(
        [&server.endpoint("/token"), &server.endpoint("/keys")],
        completed(),
        None,
        &CancellationToken::new(),
    )
    .await
}

#[tokio::test]
async fn rejects_redirects_and_redacts_provider_errors() {
    let requests = Arc::new(AtomicUsize::new(0));
    let other = requests.clone();
    let redirect = Router::new()
        .route(
            "/token",
            post(|| async { Redirect::temporary("/unexpected") }),
        )
        .route(
            "/unexpected",
            post(move || async move {
                other.fetch_add(1, Ordering::SeqCst);
            }),
        );
    assert_eq!(run(redirect).await.err(), Some(UNAVAILABLE));
    assert_eq!(requests.load(Ordering::SeqCst), 0);

    let expired = Router::new().route(
        "/token",
        post(|| async {
            (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({"error":"invalid_grant", "error_description":"fixture-code"})),
            )
        }),
    );
    assert_eq!(run(expired).await.err(), Some(EXPIRED_CODE));

    let other = Router::new().route(
        "/token",
        post(|| async {
            (
                StatusCode::BAD_REQUEST,
                axum::Json(json!({"error":"provider-specific-secret"})),
            )
        }),
    );
    assert_eq!(run(other).await.err(), Some(UNAVAILABLE));
}

#[tokio::test]
async fn rejects_oversized_bodies_and_handles_cancellation_during_exchange() {
    let oversized = Router::new().route("/token", post(|| async { vec![b'x'; BODY_LIMIT + 1] }));
    assert_eq!(run(oversized).await.err(), Some(INVALID));

    let chunked = Router::new().route(
        "/token",
        post(|| async {
            // Drop the exact size hint so the server generates a chunked body.
            Body::from_stream(Body::from(vec![b'x'; BODY_LIMIT + 1]).into_data_stream())
        }),
    );
    assert_eq!(run(chunked).await.err(), Some(INVALID));

    let seen = Arc::new(tokio::sync::Notify::new());
    let server_signal = seen.clone();
    let stalled = Router::new().route(
        "/token",
        post(move || async move {
            server_signal.notify_one();
            std::future::pending::<StatusCode>().await
        }),
    );
    let server = Server::start(stalled).await.unwrap();
    let cancellation = CancellationToken::new();
    let stop = async {
        seen.notified().await;
        cancellation.cancel();
    };
    let token = server.endpoint("/token");
    let keys = server.endpoint("/keys");
    let (result, ()) = tokio::time::timeout(Duration::from_secs(5), async {
        tokio::join!(
            redeem([&token, &keys], completed(), None, &cancellation),
            stop
        )
    })
    .await
    .unwrap();
    assert_eq!(result.err(), Some(CANCELLED));
}

#[tokio::test]
async fn valid_credentials_require_a_verified_identity_and_token_response_scopes() {
    let now = unix_seconds().unwrap();
    let mut claims = oidc::fixture::claims("oaiapp_fixture", "fixture-nonce");
    claims["iat"] = json!(now);
    claims["exp"] = json!(now + 90);
    let jwt = oidc::fixture::sign(&oidc::fixture::header(), &claims);
    let base = json!({
        "access_token":"access", "refresh_token":"refresh", "id_token":jwt.as_str(),
        "token_type":"Bearer", "expires_in":3600,
        "scope":"offline_access openid resource.invoke chatgpt.tokens.use.direct",
    });
    let router = |payload| {
        Router::new()
            .route("/token", post(move || async move { axum::Json(payload) }))
            .route("/keys", get(|| async { oidc::fixture::keys() }))
    };
    let session = run(router(base.clone())).await.unwrap();
    assert_eq!(session.identity.subject, oidc::fixture::SUBJECT);
    assert_eq!(session.refresh_token.as_str(), "refresh");

    for (field, value, error) in [
        (
            "scope",
            json!("offline_access openid resource.invoke chatgpt.tokens.use.direct.extra"),
            MISSING_PLAN,
        ),
        (
            "scope",
            json!("offline_access resource.invoke chatgpt.tokens.use.direct"),
            INVALID,
        ),
        ("token_type", json!("Basic"), INVALID),
        ("refresh_token", json!(""), INVALID),
        ("expires_in", json!(0), INVALID),
        ("expires_in", json!(u64::MAX), INVALID),
    ] {
        let mut response = base.clone();
        response[field] = value;
        assert_eq!(run(router(response)).await.err(), Some(error));
    }
}
