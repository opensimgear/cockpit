use super::*;
use crate::mcp::provider_http::client;
use tokio::net::TcpStream;

const CLIENT: &str = "oaiapp_fixture";

fn query(attempt: &Attempt, fields: &[(&str, &str)]) -> Url {
    let mut url = attempt.callback_uri.clone();
    url.query_pairs_mut().extend_pairs(fields.iter().copied());
    url
}

#[tokio::test]
async fn loopback_returns_the_original_pkce_proof_after_matching_state() {
    let host = Uuid::new_v4();
    let attempt = Attempt::bind(
        CLIENT,
        host,
        Duration::from_secs(5),
        CancellationToken::new(),
    )
    .await
    .unwrap();
    let params: std::collections::BTreeMap<_, _> = attempt.authorize_uri.query_pairs().collect();
    assert_eq!(
        attempt.authorize_uri.origin().ascii_serialization(),
        "https://auth.openai.com"
    );
    assert_eq!(params["ext_agent_host_id"], host.to_string());
    assert_eq!(params["redirect_uri"], attempt.callback_uri.as_str());
    assert_eq!(params["code_challenge_method"], "S256");
    assert_ne!(params["state"], params["nonce"]);
    assert!(!params.contains_key("code_verifier"));

    let wrong = query(&attempt, &[("state", "unrelated"), ("code", "fixture")]);
    let wrong_client = query(
        &attempt,
        &[
            ("state", &params["state"]),
            ("code", "fixture"),
            ("client_id", "oaiapp_other"),
        ],
    );
    let duplicate = query(
        &attempt,
        &[
            ("state", &params["state"]),
            ("state", &params["state"]),
            ("code", "fixture"),
        ],
    );
    let valid = query(
        &attempt,
        &[
            ("state", &params["state"]),
            ("code", "fixture"),
            ("client_id", CLIENT),
        ],
    );
    let callback = attempt.callback_uri.clone();
    let mut incorrect_path = valid.clone();
    incorrect_path.set_path("/other");
    let challenge = params["code_challenge"].to_string();
    let task = tokio::spawn(attempt.wait());
    let client = client(Duration::from_secs(2)).unwrap();
    for rejected in [wrong, wrong_client, duplicate] {
        assert_eq!(
            client.get(rejected).send().await.unwrap().status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        client.get(incorrect_path).send().await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        client.head(valid.clone()).send().await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        client
            .get(valid.clone())
            .header(header::HOST, "localhost")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    let response = client.get(valid).send().await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()[header::REFERRER_POLICY], "no-referrer");
    let completed = task.await.unwrap().unwrap();
    assert!(matches!(completed.outcome, Outcome::Granted(code) if code.as_str() == "fixture"));
    assert_eq!(completed.callback_uri, callback);
    assert_eq!(
        URL_SAFE_NO_PAD.encode(Sha256::digest(completed.verifier.as_bytes())),
        challenge
    );
    assert!(
        TcpStream::connect((Ipv4Addr::LOCALHOST, callback.port().unwrap()))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn attempts_expire_cancel_and_reject_malformed_callbacks() {
    let cancellation = CancellationToken::new();
    let attempt = Attempt::bind(
        CLIENT,
        Uuid::new_v4(),
        Duration::from_secs(5),
        cancellation.clone(),
    )
    .await
    .unwrap();
    let state = &attempt.callback.state;
    assert!(matches!(
        attempt
            .callback
            .parse(&format!("state={state}&error=access_denied")),
        Some(Outcome::Denied)
    ));
    assert!(matches!(
        attempt
            .callback
            .parse(&format!("state={state}&error=server_error")),
        Some(Outcome::ProviderError)
    ));
    for value in [
        format!("state={state}&code="),
        format!("state={state}&code=first&code=second"),
        format!("state={state}&error=access_denied&code=fixture"),
        format!("state={state}&code=with%20space"),
        format!("state={state}&code=invalid#fragment"),
        format!("state={state}&code={}", "x".repeat(MAX_QUERY)),
    ] {
        assert!(attempt.callback.parse(&value).is_none());
    }
    cancellation.cancel();
    assert!(matches!(
        attempt.wait().await.unwrap().outcome,
        Outcome::Cancelled
    ));
    let expired = Attempt::bind(
        CLIENT,
        Uuid::new_v4(),
        Duration::ZERO,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert!(matches!(
        expired.wait().await.unwrap().outcome,
        Outcome::Expired
    ));
}
