use super::*;
use crate::mcp::chatgpt_auth::oidc::Identity;
use std::fs;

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
