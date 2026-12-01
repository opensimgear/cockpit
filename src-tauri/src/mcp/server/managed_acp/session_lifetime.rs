use std::future::Future;
use tokio::{
    sync::oneshot,
    time::{timeout, Duration},
};

const STARTUP_TIMEOUT: Duration = Duration::from_secs(30);

/// Chat owns its child until the protocol finishes or the run is cancelled.
/// Connection checks and the Auto classifier retain their explicit deadlines.
pub(super) async fn wait_session<T>(
    work: impl Future<Output = Result<T, String>>,
    ready: oneshot::Receiver<()>,
    prompt_timeout: Option<Duration>,
) -> Result<T, String> {
    if let Some(limit) = prompt_timeout {
        return timeout(limit, work).await.unwrap_or_else(|_| {
            Err("The ACP agent did not finish its connection or validation check in time.".into())
        });
    }
    tokio::pin!(work);
    tokio::select! {
        result = &mut work => result,
        initialized = timeout(STARTUP_TIMEOUT, ready) => {
            match initialized {
                Ok(Ok(())) => work.await,
                _ => Err("The ACP agent did not finish its connection setup in time.".into()),
            }
        }
    }
}

#[cfg(test)]
#[path = "session_lifetime_tests.rs"]
mod tests;
