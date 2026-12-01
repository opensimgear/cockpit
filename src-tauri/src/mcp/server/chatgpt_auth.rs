//! Native OAuth callback plumbing. The development fixture never contacts OpenAI.
#[path = "chatgpt_auth/exchange.rs"]
mod exchange;
#[path = "chatgpt_auth/host_id.rs"]
mod host_id;
#[path = "chatgpt_auth/loopback.rs"]
mod loopback;
#[path = "chatgpt_auth/oidc.rs"]
mod oidc;
#[path = "chatgpt_auth/vault.rs"]
mod vault;

use loopback::{Attempt, Outcome};
use serde::Serialize;
use std::{sync::Mutex, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const FIXTURE_CLIENT: &str = "oaiapp_cockpit_dev_fixture";
const FIXTURE_TIMEOUT: Duration = Duration::from_secs(6);
static ACTIVE_FIXTURE: Mutex<Option<FixtureAttempt>> = Mutex::new(None);

struct FixtureAttempt {
    id: Uuid,
    cancellation: CancellationToken,
}

impl Drop for FixtureAttempt {
    fn drop(&mut self) {
        self.cancellation.cancel();
    }
}

struct FixtureLease(Uuid);

impl Drop for FixtureLease {
    fn drop(&mut self) {
        let mut active = ACTIVE_FIXTURE
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active.as_ref().is_some_and(|attempt| attempt.id == self.0) {
            active.take();
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FixtureReady {
    authorization_uri: String,
    callback_uri: String,
    stored_session: bool,
    stored_account: bool,
    revocation_unconfirmed: bool,
}

#[derive(Serialize)]
pub(crate) struct FixtureResult {
    state: &'static str,
}

fn require_fixture(window: &tauri::WebviewWindow) -> Result<(), String> {
    super::ollama::require_local(window)?;
    if !cfg!(debug_assertions)
        || std::env::var_os("OSG_DEV_CHATGPT_AUTH_FIXTURE").as_deref() != Some("1".as_ref())
    {
        return Err("The ChatGPT callback fixture is available only in an explicitly enabled development launch.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn mcp_chatgpt_callback_fixture(
    window: tauri::WebviewWindow,
    request_id: Uuid,
    on_ready: tauri::ipc::JavaScriptChannelId,
) -> Result<FixtureResult, String> {
    require_fixture(&window)?;
    let cancellation = CancellationToken::new();
    let lease = {
        let mut active = ACTIVE_FIXTURE
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if active.is_some() {
            return Err("A ChatGPT callback fixture is already running.".into());
        }
        *active = Some(FixtureAttempt {
            id: request_id,
            cancellation: cancellation.clone(),
        });
        FixtureLease(request_id)
    };
    let host = host_id::load().await?;
    #[cfg(debug_assertions)]
    let (vault, status) = tokio::task::spawn_blocking(move || {
        let vault = vault::Vault::for_host(host)?;
        let status = vault.status(FIXTURE_CLIENT, oidc::fixture::SUBJECT)?;
        Ok::<_, String>((vault, status))
    })
    .await
    .map_err(|_| "The ChatGPT account storage worker stopped.")??;
    #[cfg(debug_assertions)]
    let flags = (
        status.as_ref().is_some_and(|status| status.has_session),
        status.is_some(),
        status
            .as_ref()
            .is_some_and(|status| status.revocation_unconfirmed),
    );
    #[cfg(not(debug_assertions))]
    let flags = (false, false, false);
    let attempt =
        Attempt::bind(FIXTURE_CLIENT, host, FIXTURE_TIMEOUT, cancellation.clone()).await?;
    let authorization_uri = attempt.authorize_uri.clone();
    let channel = on_ready.channel_on(window.as_ref().clone());
    channel
        .send(FixtureReady {
            authorization_uri: authorization_uri.to_string(),
            callback_uri: attempt.callback_uri.to_string(),
            stored_session: flags.0,
            stored_account: flags.1,
            revocation_unconfirmed: flags.2,
        })
        .map_err(|_| "The ChatGPT callback fixture window closed.")?;
    let completed = attempt.wait().await?;
    let state = match completed.outcome {
        #[cfg(debug_assertions)]
        Outcome::Granted(_) => {
            match exchange::fixture::verify(completed, &authorization_uri, &cancellation).await {
                Ok((session, issuer, sign_out)) => {
                    let result = async {
                        let writer = vault.clone();
                        let token = cancellation.clone();
                        let revision = status.map(|status| status.revision);
                        let saved = tokio::task::spawn_blocking(move || {
                            writer.save(session, revision, &token)
                        })
                        .await
                        .map_err(|_| "The ChatGPT account storage worker stopped.")??;
                        let token_url = issuer.endpoint("/token");
                        let keys_url = issuer.endpoint("/keys");
                        let first = vault
                            .refresh(
                                [&token_url, &keys_url],
                                FIXTURE_CLIENT,
                                oidc::fixture::SUBJECT,
                                saved,
                                &cancellation,
                            )
                            .await?;
                        let second = vault
                            .refresh(
                                [&token_url, &keys_url],
                                FIXTURE_CLIENT,
                                oidc::fixture::SUBJECT,
                                first,
                                &cancellation,
                            )
                            .await?;
                        if sign_out {
                            let outcome = vault
                                .sign_out(
                                    &issuer.endpoint("/revoke"),
                                    FIXTURE_CLIENT,
                                    oidc::fixture::SUBJECT,
                                    saved,
                                )
                                .await?;
                            let stored = tokio::task::spawn_blocking(move || {
                                vault.status(FIXTURE_CLIENT, oidc::fixture::SUBJECT)
                            })
                            .await
                            .map_err(|_| "The ChatGPT account storage worker stopped.")??;
                            let unconfirmed = outcome == vault::SignOut::Unconfirmed;
                            if outcome == vault::SignOut::AlreadySignedOut
                                || !stored.is_some_and(|status| {
                                    status.revision != second
                                        && status.authorization == saved
                                        && !status.has_session
                                        && status.revocation_unconfirmed == unconfirmed
                                })
                            {
                                return Err(
                                    "Cockpit could not read back the signed-out ChatGPT account.",
                                );
                            }
                            return Ok(if unconfirmed {
                                "signed-out-unconfirmed"
                            } else {
                                "signed-out"
                            });
                        }
                        let stored = tokio::task::spawn_blocking(move || {
                            vault.revision(FIXTURE_CLIENT, oidc::fixture::SUBJECT)
                        })
                        .await
                        .map_err(|_| "The ChatGPT account storage worker stopped.")??;
                        if stored != Some(second) {
                            return Err(
                                "Cockpit could not read back the refreshed ChatGPT session.",
                            );
                        }
                        Ok("session-refreshed")
                    }
                    .await;
                    match result {
                        Ok(state) => state,
                        Err(exchange::CANCELLED) => "cancelled",
                        Err(error) => return Err(error.into()),
                    }
                }
                Err(error) if error == exchange::CANCELLED => "cancelled",
                Err(error) => return Err(error),
            }
        }
        #[cfg(not(debug_assertions))]
        Outcome::Granted(_) => {
            return Err("The ChatGPT exchange fixture is only available in development.".into())
        }
        Outcome::Denied => "denied",
        Outcome::ProviderError => "provider-error",
        Outcome::Cancelled => "cancelled",
        Outcome::Expired => "expired",
    };
    drop(lease);
    Ok(FixtureResult { state })
}

#[tauri::command]
pub fn mcp_chatgpt_callback_fixture_stop(
    window: tauri::WebviewWindow,
    request_id: Uuid,
) -> Result<bool, String> {
    require_fixture(&window)?;
    let active = ACTIVE_FIXTURE
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some(attempt) = active.as_ref().filter(|attempt| attempt.id == request_id) {
        attempt.cancellation.cancel();
        return Ok(true);
    }
    Ok(false)
}
