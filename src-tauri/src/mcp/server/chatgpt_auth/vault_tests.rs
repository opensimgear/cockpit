use super::*;
use crate::mcp::chatgpt_auth::oidc::Identity;
use std::fs;

#[tokio::test]
async fn sign_out_retries_after_local_retirement_and_preserves_other_accounts() {
    use crate::mcp::chatgpt_auth::exchange::fixture::Server;
    use axum::{http::StatusCode, routing::post, Form, Router};
    use std::{
        collections::BTreeMap,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
    };

    let directory = directory();
    let vault = Vault {
        directory: directory.path().join("accounts"),
        host: Uuid::new_v4(),
    };
    let token = CancellationToken::new();
    let authorization = vault
        .save(session("client", "user", "secret-access"), None, &token)
        .unwrap();
    let other = vault
        .save(session("client", "other-user", "untouched"), None, &token)
        .unwrap();
    let attempts = Arc::new(AtomicUsize::new(0));
    let calls = attempts.clone();
    let readback = vault.clone();
    let server = Server::start(Router::new().route(
        "/revoke",
        post(
            move |Form(form): Form<BTreeMap<String, String>>| async move {
                assert_eq!(form.len(), 3);
                assert_eq!(form["client_id"], "client");
                assert_eq!(form["token_type_hint"], "refresh_token");
                assert_eq!(form["token"], "protected-refresh-credential");
                let current = readback.status("client", "user").unwrap().unwrap();
                assert!(!current.has_session && current.revocation_unconfirmed);
                if calls.fetch_add(1, Ordering::SeqCst) == 0 {
                    StatusCode::SERVICE_UNAVAILABLE
                } else {
                    StatusCode::OK
                }
            },
        ),
    ))
    .await
    .unwrap();
    let endpoint = server.endpoint("/revoke");
    assert_eq!(
        vault
            .sign_out(&endpoint, "client", "user", authorization)
            .await,
        Ok(SignOut::Confirmed)
    );
    assert_eq!(
        vault
            .sign_out(&endpoint, "client", "user", authorization)
            .await,
        Ok(SignOut::AlreadySignedOut)
    );
    assert_eq!(attempts.load(Ordering::SeqCst), 2);
    assert_eq!(vault.revision("client", "other-user").unwrap(), Some(other));
    let record = vault
        .read(&vault.path("client", "user"), "client", "user")
        .unwrap()
        .unwrap();
    assert_eq!(record.authorization, authorization);
    assert!(
        record.access_token.is_empty()
            && record.refresh_token.is_empty()
            && record.id_token.is_empty()
    );
    assert!(!record.revocation_unconfirmed);
}

#[tokio::test]
async fn sign_out_rejects_an_older_login_and_reports_unconfirmed_revocation() {
    use crate::mcp::chatgpt_auth::exchange::fixture::Server;
    use axum::{http::StatusCode, routing::post, Router};
    let directory = directory();
    let vault = Vault {
        directory: directory.path().join("accounts"),
        host: Uuid::new_v4(),
    };
    let token = CancellationToken::new();
    let older = vault
        .save(session("client", "user", "previous-login"), None, &token)
        .unwrap();
    let current = vault
        .save(session("client", "user", "new-login"), Some(older), &token)
        .unwrap();
    let server =
        Server::start(Router::new().route("/revoke", post(|| async { StatusCode::BAD_REQUEST })))
            .await
            .unwrap();
    let endpoint = server.endpoint("/revoke");
    assert_eq!(
        vault.sign_out(&endpoint, "client", "user", older).await,
        Err(CHANGED)
    );
    assert!(vault.status("client", "user").unwrap().unwrap().has_session);
    assert_eq!(
        vault.sign_out(&endpoint, "client", "user", current).await,
        Ok(SignOut::Unconfirmed)
    );
    assert_eq!(
        vault.sign_out(&endpoint, "client", "user", current).await,
        Ok(SignOut::Unconfirmed)
    );
    let status = vault.status("client", "user").unwrap().unwrap();
    assert!(!status.has_session && status.revocation_unconfirmed);
    assert_ne!(status.revision, current);
    assert_eq!(status.authorization, current);
}

fn session(client: &str, subject: &str, access: &str) -> Session {
    Session {
        client_id: client.into(),
        identity: Identity {
            subject: subject.into(),
            email: Some("same@example.invalid".into()),
        },
        access_token: Zeroizing::new(access.into()),
        refresh_token: Zeroizing::new("protected-refresh-credential".into()),
        id_token: Zeroizing::new("protected-id-credential".into()),
        expires_at: 1_800_000_000,
        scope: "offline_access openid resource.invoke chatgpt.tokens.use.direct".into(),
    }
}

fn directory() -> tempfile::TempDir {
    tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap()
}

#[test]
fn native_vault_reopens_accounts_and_rejects_copied_or_tampered_records() {
    let directory = directory();
    let host = Uuid::new_v4();
    let vault = || Vault {
        directory: directory.path().join("accounts"),
        host,
    };
    let first = vault();
    let cancellation = CancellationToken::new();
    assert_eq!(first.revision("client-a", "user-a").unwrap(), None);
    let a = first
        .save(
            session("client-a", "user-a", "protected-access-credential"),
            None,
            &cancellation,
        )
        .unwrap();
    let b = first
        .save(
            session("client-b", "user-a", "another-protected-credential"),
            None,
            &cancellation,
        )
        .unwrap();
    let path_a = first.path("client-a", "user-a");
    let path_b = first.path("client-b", "user-a");
    assert_ne!(path_a, path_b);
    let sealed_a = fs::read(&path_a).unwrap();
    for plaintext in [
        "protected-access-credential",
        "protected-refresh-credential",
        "protected-id-credential",
        "same@example.invalid",
    ] {
        assert!(!sealed_a
            .windows(plaintext.len())
            .any(|window| window == plaintext.as_bytes()));
    }
    let reopened = vault();
    assert_eq!(reopened.revision("client-a", "user-a").unwrap(), Some(a));
    assert_eq!(reopened.revision("client-b", "user-a").unwrap(), Some(b));
    let record = reopened
        .read(&path_a, "client-a", "user-a")
        .unwrap()
        .unwrap();
    assert_eq!(record.access_token.as_str(), "protected-access-credential");
    assert_eq!(
        record.refresh_token.as_str(),
        "protected-refresh-credential"
    );
    assert_eq!(record.id_token.as_str(), "protected-id-credential");
    let other_host = Vault {
        host: Uuid::new_v4(),
        ..vault()
    };
    assert_eq!(
        other_host.revision("client-a", "user-a").unwrap_err(),
        INVALID
    );

    fs::write(&path_b, &sealed_a).unwrap();
    assert_eq!(
        reopened.revision("client-b", "user-a").unwrap_err(),
        INVALID
    );
    fs::write(&path_a, vec![0; MAX_SEALED + 1]).unwrap();
    assert_eq!(
        reopened.revision("client-a", "user-a").unwrap_err(),
        INVALID
    );
    let mut tampered = sealed_a;
    tampered[0] ^= 0xff;
    fs::write(&path_a, &tampered).unwrap();
    assert_eq!(
        reopened
            .save(
                session("client-a", "user-a", "replacement"),
                Some(a),
                &cancellation
            )
            .unwrap_err(),
        INVALID
    );
    assert_eq!(fs::read(path_a).unwrap(), tampered);
}

#[test]
fn cancelled_and_stale_writes_keep_the_current_record() {
    let directory = directory();
    let vault = Vault {
        directory: directory.path().join("accounts"),
        host: Uuid::new_v4(),
    };
    let cancellation = CancellationToken::new();
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    assert_eq!(
        vault
            .save(session("client", "user", "abandoned"), None, &cancelled)
            .unwrap_err(),
        CANCELLED
    );
    assert_eq!(vault.revision("client", "user").unwrap(), None);

    let initial = vault
        .save(session("client", "user", "first"), None, &cancellation)
        .unwrap();
    let ready = std::sync::Barrier::new(2);
    let save = |value| {
        ready.wait();
        vault.save(
            session("client", "user", value),
            Some(initial),
            &cancellation,
        )
    };
    std::thread::scope(|scope| {
        let one = scope.spawn(|| save("replacement-a"));
        let two = scope.spawn(|| save("replacement-b"));
        let results = [one.join().unwrap(), two.join().unwrap()];
        assert_eq!(
            results
                .iter()
                .filter(|result| result.as_ref().err() == Some(&CHANGED))
                .count(),
            1
        );
        let written = results.into_iter().find_map(Result::ok).unwrap();
        assert_eq!(vault.revision("client", "user").unwrap(), Some(written));
    });
}

#[tokio::test]
async fn rotating_refresh_serializes_requests_and_persists_replacement() {
    use crate::mcp::chatgpt_auth::exchange::fixture::Server;
    use axum::{routing::post, Json, Router};
    use serde_json::json;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };

    let directory = directory();
    let vault = Vault {
        directory: directory.path().join("accounts"),
        host: Uuid::new_v4(),
    };
    let token = CancellationToken::new();
    let revision = vault
        .save(session("client", "user", "before"), None, &token)
        .unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let requests = count.clone();
    let server = Server::start(Router::new().route("/token", post(move || async move {
        requests.fetch_add(1, Ordering::SeqCst);
        Json(json!({"token_type":"Bearer", "expires_in":3600, "access_token":"rotated-access", "refresh_token":"rotated-refresh"}))
    }))).await.unwrap();
    let endpoint = server.endpoint("/token");
    let keys = server.endpoint("/keys");
    let endpoints = [&*endpoint, &*keys];
    let (a, b) = tokio::join!(
        vault.refresh(endpoints, "client", "user", revision, &token),
        vault.refresh(endpoints, "client", "user", revision, &token)
    );
    assert_eq!(count.load(Ordering::SeqCst), 1);
    let successes = [a, b];
    assert_eq!(
        successes
            .iter()
            .filter(|result| matches!(result, Err(CHANGED)))
            .count(),
        1
    );
    let current = vault
        .read(&vault.path("client", "user"), "client", "user")
        .unwrap()
        .unwrap();
    assert_eq!(
        successes.into_iter().find_map(Result::ok),
        Some(current.revision)
    );
    assert_eq!(current.access_token.as_str(), "rotated-access");
    assert_eq!(current.refresh_token.as_str(), "rotated-refresh");
    assert!(!current.renewal_pending);
    assert_eq!(current.id_token.as_str(), "protected-id-credential");
}

#[tokio::test]
async fn uncertain_refresh_is_fenced_and_unusable_tokens_are_cleared() {
    use crate::mcp::chatgpt_auth::exchange::fixture::Server;
    use axum::{http::StatusCode, routing::post, Json, Router};
    use serde_json::json;

    let directory = directory();
    let vault = Vault {
        directory: directory.path().join("accounts"),
        host: Uuid::new_v4(),
    };
    let token = CancellationToken::new();
    let revision = vault
        .save(session("client", "user", "before"), None, &token)
        .unwrap();
    let server =
        Server::start(Router::new().route("/token", post(|| async { StatusCode::BAD_GATEWAY })))
            .await
            .unwrap();
    let endpoint = server.endpoint("/token");
    let endpoints = [&*endpoint, &*endpoint];
    let first = vault
        .refresh(endpoints, "client", "user", revision, &token)
        .await
        .unwrap_err();
    let record = vault
        .read(&vault.path("client", "user"), "client", "user")
        .unwrap()
        .unwrap();
    assert!(record.renewal_pending);
    assert_eq!(
        record.refresh_token.as_str(),
        "protected-refresh-credential"
    );
    assert_eq!(
        vault
            .refresh(endpoints, "client", "user", revision, &token)
            .await
            .unwrap_err(),
        first
    );

    let revision = vault
        .save(
            session("client", "user", "reauthorized"),
            Some(revision),
            &token,
        )
        .unwrap();
    let server = Server::start(Router::new().route(
        "/token",
        post(|| async {
            (
                StatusCode::BAD_REQUEST,
                Json(json!({"error":"refresh_token_invalidated"})),
            )
        }),
    ))
    .await
    .unwrap();
    let endpoint = server.endpoint("/token");
    assert!(vault
        .refresh([&endpoint, &endpoint], "client", "user", revision, &token)
        .await
        .is_err());
    let record = vault
        .read(&vault.path("client", "user"), "client", "user")
        .unwrap()
        .unwrap();
    assert_eq!(record.subject, "user");
    assert!(
        record.access_token.is_empty()
            && record.refresh_token.is_empty()
            && record.id_token.is_empty()
    );
    assert!(!record.renewal_pending);
}
