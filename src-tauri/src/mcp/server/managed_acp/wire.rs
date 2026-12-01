use serde_json::{Value, json};
use std::path::Path;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const MAX_FRAME_BYTES: usize = 64 * 1024;
const MAX_INTERVENING_MESSAGES: usize = 8;
const MAX_SESSION_ID_BYTES: usize = 256;
const MAX_AGENT_NAME_BYTES: usize = 128;
const INVALID: &str = "The installed agent returned an invalid ACP handshake.";

pub(super) async fn check<R, W>(
    mut read: R,
    mut write: W,
    cwd: &Path,
) -> Result<super::Probe, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    send(
        &mut write,
        json!({
            "jsonrpc":"2.0",
            "id":1,
            "method":"initialize",
            "params":{
                "protocolVersion":1,
                "clientCapabilities":{},
                "clientInfo":{
                    "name":"opensimgear-cockpit",
                    "title":"OpenSimGear Cockpit",
                    "version":env!("CARGO_PKG_VERSION")
                }
            }
        }),
    )
    .await?;
    let initialized = response(&mut read, &mut write, 1).await?;
    let version = initialized["protocolVersion"].as_u64().ok_or(INVALID)?;
    if version != 1 {
        return Err("The installed agent does not support ACP version 1.".into());
    }

    send(
        &mut write,
        json!({
            "jsonrpc":"2.0",
            "id":2,
            "method":"session/new",
            "params":{"cwd":cwd.to_string_lossy(),"mcpServers":[]}
        }),
    )
    .await?;
    let session = response(&mut read, &mut write, 2).await?;
    let session_id = session["sessionId"].as_str().ok_or(INVALID)?;
    if session_id.is_empty()
        || session_id.len() > MAX_SESSION_ID_BYTES
        || session_id.trim() != session_id
        || session_id.chars().any(char::is_control)
    {
        return Err(INVALID.into());
    }

    let agent_name = initialized["agentInfo"]["name"].as_str().and_then(|name| {
        (!name.is_empty()
            && name.len() <= MAX_AGENT_NAME_BYTES
            && name.trim() == name
            && !name.chars().any(char::is_control))
        .then(|| name.to_owned())
    });
    Ok(super::Probe {
        protocol_version: 1,
        agent_name,
    })
}

async fn send<W: AsyncWrite + Unpin>(write: &mut W, message: Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(&message).map_err(|_| INVALID.to_owned())?;
    bytes.push(b'\n');
    write
        .write_all(&bytes)
        .await
        .map_err(|_| "The installed agent stopped during ACP initialization.".to_owned())?;
    write
        .flush()
        .await
        .map_err(|_| "The installed agent stopped during ACP initialization.".into())
}

async fn response<R, W>(read: &mut R, write: &mut W, expected: u64) -> Result<Value, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    for _ in 0..=MAX_INTERVENING_MESSAGES {
        let mut line = Vec::new();
        let count = (&mut *read)
            .take((MAX_FRAME_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "The installed agent response could not be read.".to_owned())?;
        if count == 0 {
            return Err("The installed agent stopped during ACP initialization.".into());
        }
        if count > MAX_FRAME_BYTES || line.last() != Some(&b'\n') {
            return Err("The installed agent exceeded the ACP message limit.".into());
        }
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let message: Value = serde_json::from_slice(&line).map_err(|_| INVALID.to_owned())?;
        if message["jsonrpc"] != "2.0" {
            return Err(INVALID.into());
        }

        if let Some(method) = message["method"].as_str() {
            if let Some(id) = message.get("id") {
                if !id.is_string() && !id.is_number() {
                    return Err(INVALID.into());
                }
                send(
                    write,
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported ACP method."}}),
                )
                .await?;
            } else if method.is_empty() || method.len() > MAX_AGENT_NAME_BYTES {
                return Err(INVALID.into());
            }
            continue;
        }

        if message["id"].as_u64() != Some(expected) {
            return Err(INVALID.into());
        }
        if message.get("error").is_some() {
            return Err(
                "The installed agent rejected ACP initialization or session creation.".into(),
            );
        }
        return message
            .get("result")
            .filter(|result| result.is_object())
            .cloned()
            .ok_or_else(|| INVALID.into());
    }
    Err("The installed agent sent too many messages during ACP initialization.".into())
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;
