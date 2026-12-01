use super::{ollama::STOPPED, AssistantRun};
use bytes::{Buf, Bytes};
use std::{
    io::{self, Read},
    sync::Arc,
    time::Duration,
};
use tokio::{sync::mpsc, task};

pub(super) fn client(read_timeout: Duration) -> Result<reqwest::Client, String> {
    let roots = rustls::RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };
    let tls = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|_| "Could not configure provider TLS.")?
    .with_root_certificates(roots)
    .with_no_client_auth();
    reqwest::Client::builder()
        .tls_backend_preconfigured(tls)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .pool_max_idle_per_host(0)
        .connect_timeout(Duration::from_secs(5))
        .read_timeout(read_timeout)
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|_| "Could not start the provider HTTP client.".into())
}

pub(super) async fn decode<T: Send + 'static>(
    run: &AssistantRun,
    response: reqwest::Response,
    parse: impl FnOnce(BodyReader) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (sender, receiver) = mpsc::channel(2);
    let mut worker = task::spawn_blocking(move || {
        parse(BodyReader {
            chunk: Bytes::new(),
            receiver,
        })
    });
    let cancelled = tokio::select! {
        biased;
        _ = run.cancelled() => true,
        result = &mut worker => return result.map_err(|_| "The local assistant worker stopped.")?,
        _ = forward(response, sender) => false,
    };
    // Dropping the forwarder closes both the HTTP body and the byte channel.
    // Reap the parser before releasing the exchange slot.
    let result = worker
        .await
        .map_err(|_| "The local assistant worker stopped.")?;
    if cancelled {
        Err(STOPPED.into())
    } else {
        result
    }
}

async fn forward(mut response: reqwest::Response, sender: mpsc::Sender<io::Result<Bytes>>) {
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if !chunk.is_empty() && sender.send(Ok(chunk)).await.is_err() {
                    return;
                }
            }
            Ok(None) => return,
            Err(_) => {
                let _ = sender
                    .send(Err(io::Error::other("Could not read the provider body.")))
                    .await;
                return;
            }
        }
    }
}

pub(super) struct BodyReader {
    chunk: Bytes,
    receiver: mpsc::Receiver<io::Result<Bytes>>,
}

impl Read for BodyReader {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        if output.is_empty() {
            return Ok(0);
        }
        if self.chunk.is_empty() {
            let Some(chunk) = self.receiver.blocking_recv() else {
                return Ok(0);
            };
            self.chunk = chunk?;
        }
        let length = output.len().min(self.chunk.len());
        output[..length].copy_from_slice(&self.chunk[..length]);
        self.chunk.advance(length);
        Ok(length)
    }
}
