//! Native OAuth callback plumbing. The development fixture never contacts OpenAI.
#[path = "chatgpt_auth/host_id.rs"]
mod host_id;
#[path = "chatgpt_auth/loopback.rs"]
mod loopback;
#[path = "chatgpt_auth/oidc.rs"]
mod oidc;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use loopback::{Attempt, Outcome};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{sync::Mutex, time::Duration};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const FIXTURE_CLIENT: &str = "oaiapp_cockpit_dev_fixture";
const FIXTURE_CODE: &str = "cockpit-synthetic-authorization-code";
const FIXTURE_WRONG_NONCE_CODE: &str = "cockpit-synthetic-wrong-nonce";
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
    let attempt = Attempt::bind(FIXTURE_CLIENT, host, FIXTURE_TIMEOUT, cancellation).await?;
    let authorization_uri = attempt.authorize_uri.clone();
    let channel = on_ready.channel_on(window.as_ref().clone());
    channel
        .send(FixtureReady {
            authorization_uri: authorization_uri.to_string(),
            callback_uri: attempt.callback_uri.to_string(),
        })
        .map_err(|_| "The ChatGPT callback fixture window closed.")?;
    let completed = attempt.wait().await?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(completed.verifier.as_bytes()));
    let pairs: std::collections::BTreeMap<_, _> = authorization_uri.query_pairs().collect();
    if pairs.get("code_challenge").map(|value| value.as_ref()) != Some(challenge.as_str())
        || pairs.get("nonce").map(|value| value.as_ref()) != Some(completed.nonce.as_str())
        || pairs.get("redirect_uri").map(|value| value.as_ref())
            != Some(completed.callback_uri.as_str())
    {
        return Err(
            "The ChatGPT callback fixture did not retain the original authorization proof.".into(),
        );
    }
    let state = match completed.outcome {
        Outcome::Granted(code)
            if matches!(code.as_str(), FIXTURE_CODE | FIXTURE_WRONG_NONCE_CODE) =>
        {
            #[cfg(debug_assertions)]
            oidc::fixture::verify(
                &completed.nonce,
                FIXTURE_CLIENT,
                code.as_str() == FIXTURE_WRONG_NONCE_CODE,
            )?;
            "identity-verified"
        }
        Outcome::Granted(_) => {
            return Err("The ChatGPT callback fixture received a different synthetic code.".into())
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
