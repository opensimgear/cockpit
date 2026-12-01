use axum::{
    extract::{RawQuery, State},
    http::{header, HeaderMap, Method, StatusCode},
    response::IntoResponse,
    routing::get,
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ring::rand::{SecureRandom, SystemRandom};
use sha2::{Digest, Sha256};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    sync::{Arc, Mutex},
    time::Duration,
};
use subtle::ConstantTimeEq;
use tauri::Url;
use tokio::{net::TcpListener, sync::oneshot, time};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use zeroize::Zeroizing;

const CALLBACK_PATH: &str = "/auth/callback";
const AUTHORIZE: &str = "https://auth.openai.com/api/accounts/authorize";
pub(super) const RESOURCE: &str = "https://api.openai.com/v1";
const SCOPES: &str =
    "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
const MAX_QUERY: usize = 4096;
const MAX_CODE: usize = 2048;

pub(super) enum Outcome {
    Granted(Zeroizing<String>),
    Denied,
    ProviderError,
    Cancelled,
    Expired,
}

pub(super) struct Attempt {
    listener: TcpListener,
    callback: Arc<Callback>,
    outcome: oneshot::Receiver<Outcome>,
    pub(super) callback_uri: Url,
    pub(super) authorize_uri: Url,
    verifier: Zeroizing<String>,
    nonce: String,
}

pub(super) struct Completed {
    pub(super) client_id: String,
    pub(super) callback_uri: Url,
    pub(super) verifier: Zeroizing<String>,
    pub(super) nonce: String,
    pub(super) outcome: Outcome,
}

struct Callback {
    authority: String,
    client_id: String,
    state: String,
    expires: time::Instant,
    cancellation: CancellationToken,
    outcome: Mutex<Option<oneshot::Sender<Outcome>>>,
}

impl Attempt {
    pub(super) async fn bind(
        client_id: &str,
        host_id: Uuid,
        lifetime: Duration,
        cancellation: CancellationToken,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|_| "Could not open the ChatGPT sign-in callback on loopback.")?;
        let authority = listener
            .local_addr()
            .map_err(|_| "Could not read the ChatGPT callback address.")?
            .to_string();
        let callback_uri = Url::parse(&format!("http://{authority}{CALLBACK_PATH}"))
            .map_err(|_| "Could not build the ChatGPT callback address.")?;
        let state = random_value()?;
        let nonce = random_value()?;
        let verifier = Zeroizing::new(random_value()?);
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let mut authorize_uri = Url::parse(AUTHORIZE).expect("fixed HTTPS authorization URI");
        authorize_uri.query_pairs_mut().extend_pairs([
            ("client_id", client_id),
            ("ext_agent_host_id", &host_id.to_string()),
            ("response_type", "code"),
            ("redirect_uri", callback_uri.as_str()),
            ("resource", RESOURCE),
            ("scope", SCOPES),
            ("state", &state),
            ("nonce", &nonce),
            ("code_challenge_method", "S256"),
            ("code_challenge", &challenge),
        ]);
        let (sender, outcome) = oneshot::channel();
        Ok(Self {
            listener,
            callback: Arc::new(Callback {
                authority,
                client_id: client_id.into(),
                state,
                expires: time::Instant::now() + lifetime,
                cancellation,
                outcome: Mutex::new(Some(sender)),
            }),
            outcome,
            callback_uri,
            authorize_uri,
            verifier,
            nonce,
        })
    }

    pub(super) async fn wait(mut self) -> Result<Completed, String> {
        let router = Router::new()
            .route(CALLBACK_PATH, get(receive))
            .with_state(self.callback.clone());
        let shutdown = CancellationToken::new();
        let _shutdown_guard = shutdown.clone().drop_guard();
        let graceful = shutdown.clone();
        let mut server = tokio::spawn(async move {
            axum::serve(self.listener, router)
                .with_graceful_shutdown(graceful.cancelled_owned())
                .await
        });
        let result = tokio::select! {
            biased;
            _ = self.callback.cancellation.cancelled() => Ok(Outcome::Cancelled),
            _ = time::sleep_until(self.callback.expires) => Ok(Outcome::Expired),
            reply = &mut self.outcome => reply.map_err(|_| "The ChatGPT callback stopped.".to_owned()),
            _ = &mut server => return Err("The ChatGPT callback listener stopped.".into()),
        };
        shutdown.cancel();
        if time::timeout(Duration::from_secs(1), &mut server)
            .await
            .is_err()
        {
            server.abort();
            let _ = server.await;
        }
        Ok(Completed {
            client_id: self.callback.client_id.clone(),
            outcome: result?,
            callback_uri: self.callback_uri,
            verifier: self.verifier,
            nonce: self.nonce,
        })
    }
}

fn random_value() -> Result<String, String> {
    let mut random = Zeroizing::new([0u8; 32]);
    SystemRandom::new()
        .fill(random.as_mut())
        .map_err(|_| "Could not generate secure ChatGPT sign-in state.")?;
    Ok(URL_SAFE_NO_PAD.encode(random.as_ref()))
}

async fn receive(
    State(callback): State<Arc<Callback>>,
    method: Method,
    headers: HeaderMap,
    RawQuery(query): RawQuery,
) -> impl IntoResponse {
    let status = callback.receive(method, &headers, query.as_deref());
    let message = if status == StatusCode::OK {
        "You can close this tab and return to Cockpit."
    } else {
        "This ChatGPT sign-in callback was rejected. Return to Cockpit."
    };
    (
        status,
        [
            (header::CACHE_CONTROL, "no-store"),
            (header::REFERRER_POLICY, "no-referrer"),
        ],
        message,
    )
}

impl Callback {
    fn receive(&self, method: Method, headers: &HeaderMap, query: Option<&str>) -> StatusCode {
        if method != Method::GET
            || headers.get_all(header::HOST).iter().count() != 1
            || headers
                .get(header::HOST)
                .and_then(|host| host.to_str().ok())
                != Some(self.authority.as_str())
        {
            return StatusCode::BAD_REQUEST;
        }
        let Some(result) = query.and_then(|query| self.parse(query)) else {
            return StatusCode::BAD_REQUEST;
        };
        let mut outcome = self
            .outcome
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if self.cancellation.is_cancelled() || time::Instant::now() >= self.expires {
            return StatusCode::GONE;
        }
        if outcome
            .take()
            .is_some_and(|sender| sender.send(result).is_ok())
        {
            StatusCode::OK
        } else {
            StatusCode::GONE
        }
    }

    fn parse(&self, query: &str) -> Option<Outcome> {
        if query.len() > MAX_QUERY || query.contains('#') {
            return None;
        }
        let url = Url::parse(&format!("http://127.0.0.1{CALLBACK_PATH}?{query}")).ok()?;
        let (mut state, mut client, mut code, mut error) = (None, None, None, None);
        for (name, value) in url.query_pairs() {
            let field = match name.as_ref() {
                "state" => &mut state,
                "client_id" => &mut client,
                "code" => &mut code,
                "error" => &mut error,
                _ => continue,
            };
            if field.replace(Zeroizing::new(value.into_owned())).is_some() {
                return None;
            }
        }
        if !bool::from(state?.as_bytes().ct_eq(self.state.as_bytes()))
            || client.is_some_and(|id| id.as_str() != self.client_id)
        {
            return None;
        }
        match (code, error) {
            (Some(code), None)
                if !code.is_empty()
                    && code.len() <= MAX_CODE
                    && code.bytes().all(|byte| byte.is_ascii_graphic()) =>
            {
                Some(Outcome::Granted(code))
            }
            (None, Some(error)) if error.as_str() == "access_denied" => Some(Outcome::Denied),
            (None, Some(error)) if !error.is_empty() => Some(Outcome::ProviderError),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "loopback_tests.rs"]
mod tests;
