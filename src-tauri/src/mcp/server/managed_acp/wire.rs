use serde_json::{json, Value};
use std::path::Path;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::time::{timeout_at, Duration, Instant};
use tokio_util::sync::CancellationToken;
use super::model::{self, Selection};
#[path = "session_contract.rs"]
mod session_contract;

const MAX_OUTGOING_FRAME_BYTES: usize = 64 * 1024;
// Adapters can echo a bridge result in both structured and escaped text fields.
// Bound each received JSON line independently of the prompt and answer budgets.
const MAX_INCOMING_FRAME_BYTES: usize = 2 * 1024 * 1024;
const MAX_INTERVENING_MESSAGES: usize = 8;
const MAX_PROMPT_CONTROL_MESSAGES: usize = 512;
pub(super) const MAX_PROMPT_BYTES: usize = 16 * 1024;
const MAX_ANSWER_BYTES: usize = 32 * 1024;
const MAX_SESSION_ID_BYTES: usize = 256;
const MAX_AGENT_NAME_BYTES: usize = 128;
const INVALID: &str = "The installed agent returned an invalid ACP handshake.";
const CANCELLED: &str = "The ACP operation was cancelled.";
const CANCEL_ACK_GRACE: Duration = Duration::from_millis(750);

pub(super) async fn check<R, W>(
    read: R,
    write: W,
    cwd: &Path,
    prompt: Option<&str>,
    cancellation: &CancellationToken,
    on_text: impl FnMut(&str),
) -> Result<super::Probe, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    check_restricted(read, write, cwd, prompt, cancellation, on_text, None, None).await
}

pub(super) async fn check_restricted<R, W>(
    read: R,
    write: W,
    cwd: &Path,
    prompt: Option<&str>,
    cancellation: &CancellationToken,
    on_text: impl FnMut(&str),
    required_mode: Option<&str>,
    mcp: Option<&super::NativeMcpEndpoint>,
) -> Result<super::Probe, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    check_session(
        read,
        write,
        cwd,
        prompt,
        cancellation,
        on_text,
        required_mode,
        mcp,
        Selection::Default,
        None,
        None,
    )
    .await
}

pub(super) async fn check_session<R, W>(
    mut read: R,
    mut write: W,
    cwd: &Path,
    prompt: Option<&str>,
    cancellation: &CancellationToken,
    mut on_text: impl FnMut(&str),
    required_mode: Option<&str>,
    mcp: Option<&super::NativeMcpEndpoint>,
    model_selection: Selection<'_>,
    provider: Option<super::NativeProvider>,
    started: Option<tokio::sync::oneshot::Sender<()>>,
) -> Result<super::Probe, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    if prompt.is_some_and(|prompt| prompt.trim().is_empty() || prompt.len() > MAX_PROMPT_BYTES) {
        return Err("The prompt is empty or exceeds the ACP message limit.".into());
    }

    let mut ignored_answer = String::new();
    let mut line = Vec::new();
    if cancellation.is_cancelled() {
        return Err(CANCELLED.into());
    }
    tokio::select! {
        _ = cancellation.cancelled() => return Err(CANCELLED.into()),
        result = send(
        &mut write,
        json!({
            "jsonrpc":"2.0",
            "id":1,
            "method":"initialize",
            "params":{
                "protocolVersion":1,
                "clientCapabilities":session_contract::capabilities(provider),
                "clientInfo":{
                    "name":"opensimgear-cockpit",
                    "title":"OpenSimGear Cockpit",
                    "version":env!("CARGO_PKG_VERSION")
                }
            }
        }),
    ) => result?,
    }
    let initialized = tokio::select! {
        _ = cancellation.cancelled() => return Err(CANCELLED.into()),
        result = response(
        &mut read,
        &mut write,
        1,
        None,
        &mut ignored_answer,
        &mut on_text,
        &mut line,
        cancellation,
        None,
        None,
    ) => result?,
    };
    let version = initialized["protocolVersion"].as_u64().ok_or(INVALID)?;
    if version != 1 {
        return Err("The installed agent does not support ACP version 1.".into());
    }
    session_contract::validate_initialize(provider, &initialized)?;

    let bridge_permissions = mcp.and_then(|endpoint| {
        session_contract::BridgePermissions::new(provider, &endpoint.scoped_name)
    });
    let mcp_servers = if let Some(endpoint) = mcp {
        if initialized["agentCapabilities"]["mcpCapabilities"]["http"] != true {
            return Err("The installed ACP adapter does not advertise HTTP MCP support. Update the official adapter before using Cockpit tools.".into());
        }
        json!([{"type":"http","name":bridge_permissions.as_ref().map_or("cockpit", |bridge| bridge.server),"url":endpoint.url,
            "headers":[{"name":"Authorization","value":format!("Bearer {}", endpoint.token.as_str())}]}])
    } else {
        json!([])
    };
    if cancellation.is_cancelled() {
        return Err(CANCELLED.into());
    }
    tokio::select! {
        _ = cancellation.cancelled() => return Err(CANCELLED.into()),
        result = send(
        &mut write,
        json!({
            "jsonrpc":"2.0",
            "id":2,
            "method":"session/new",
            "params":session_contract::session_params(provider, &cwd.to_string_lossy(), mcp_servers)
        }),
    ) => result?,
    }
    let session = tokio::select! {
        _ = cancellation.cancelled() => return Err(CANCELLED.into()),
        result = response(
        &mut read,
        &mut write,
        2,
        None,
        &mut ignored_answer,
        &mut on_text,
        &mut line,
        cancellation,
        None,
        None,
    ) => result?,
    };
    session_contract::validate_session(provider, &session)?;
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
    if let Some(mode) = required_mode {
        let change = session_contract::restricted_mode(&session, session_id, mode)?;
        send(
            &mut write,
            json!({
                "jsonrpc":"2.0", "id":4, "method":change.method,
                "params":change.params
            }),
        )
        .await?;
        let configured = tokio::select! {
            _ = cancellation.cancelled() => return Err(CANCELLED.into()),
            result = response(&mut read, &mut write, 4, None, &mut ignored_answer,
                &mut on_text, &mut line, cancellation, None, None) => result?,
        };
        if !change.confirmed(&configured, mode) {
            return Err("The ACP adapter did not select the required restricted mode.".into());
        }
    }
    if let Some(provider) = provider {
        if let Some(change) = model::select_model(&session, session_id, provider, model_selection)? {
            let request =
                json!({"jsonrpc":"2.0","id":5,"method":change.method,"params":change.params});
            let configured = tokio::select! {
                _ = cancellation.cancelled() => return Err(CANCELLED.into()),
                result = async {
                    send(&mut write, request).await?;
                    response(&mut read, &mut write, 5, Some(session_id), &mut ignored_answer,
                        &mut |_| {}, &mut line, cancellation, required_mode, None).await
                } => result?,
            };
            if required_mode.is_some_and(|mode| session_contract::elevated_mode(
                &json!({"sessionUpdate":"config_option_update","configOptions":configured["configOptions"]}), mode)) {
                return Err("The ACP adapter left the required restricted mode.".into());
            }
            if !change.confirmed(&configured) {
                return Err("The ACP adapter did not select the requested model.".into());
            }
        }
    }
    if let Some(started) = started {
        let _ = started.send(());
    }
    let answer = if let Some(prompt) = prompt {
        if cancellation.is_cancelled() {
            return Err(CANCELLED.into());
        }
        let prompt_write = send(
            &mut write,
            json!({
                "jsonrpc":"2.0",
                "id":3,
                "method":"session/prompt",
                "params":{
                    "sessionId":session_id,
                    "prompt":[{"type":"text","text":prompt}]
                }
            }),
        );
        tokio::select! {
            _ = cancellation.cancelled() => return Err(CANCELLED.into()),
            result = prompt_write => result?,
        }
        let mut text = String::new();
        let result = tokio::select! {
            biased;
            _ = cancellation.cancelled() => {
                let deadline = Instant::now() + CANCEL_ACK_GRACE;
                let cancel_write = send(&mut write, json!({
                    "jsonrpc":"2.0",
                    "method":"session/cancel",
                    "params":{"sessionId":session_id}
                }));
                if timeout_at(deadline, cancel_write).await.is_ok_and(|result| result.is_ok()) {
                    let mut ignored_late_text = String::new();
                    let mut ignore_chunk = |_: &str| {};
                    let _ = timeout_at(deadline, response(
                        &mut read,
                        &mut write,
                        3,
                        Some(session_id),
                        &mut ignored_late_text,
                        &mut ignore_chunk,
                        &mut line,
                        cancellation,
                        required_mode,
                        None,
                    )).await;
                }
                return Ok(super::Probe {
                    protocol_version: 1,
                    agent_name,
                    answer: Some(super::PromptAnswer { text, stop_reason: "cancelled".into() }),
                    model_catalogue: None,
                });
            }
            result = response(
                &mut read,
                &mut write,
                3,
                Some(session_id),
                &mut text,
                &mut on_text,
                &mut line,
                cancellation,
                required_mode,
                bridge_permissions,
            ) => result?,
        };
        let stop_reason = result["stopReason"].as_str().ok_or(INVALID)?;
        if !matches!(
            stop_reason,
            "end_turn" | "max_tokens" | "max_turn_requests" | "refusal" | "cancelled"
        ) {
            return Err(INVALID.into());
        }
        Some(super::PromptAnswer {
            text,
            stop_reason: stop_reason.to_owned(),
        })
    } else {
        None
    };

    Ok(super::Probe {
        protocol_version: 1,
        agent_name,
        answer,
        model_catalogue: provider.filter(|_| prompt.is_none()).map(|provider| model::catalogue(&session, provider)),
    })
}

async fn send<W: AsyncWrite + Unpin>(write: &mut W, message: Value) -> Result<(), String> {
    let mut bytes = serde_json::to_vec(&message).map_err(|_| INVALID.to_owned())?;
    if bytes.len() >= MAX_OUTGOING_FRAME_BYTES {
        return Err("The ACP message exceeds the configured size limit.".into());
    }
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

async fn response<R, W>(
    read: &mut R,
    write: &mut W,
    expected: u64,
    update_session: Option<&str>,
    answer: &mut String,
    on_text: &mut impl FnMut(&str),
    line: &mut Vec<u8>,
    cancellation: &CancellationToken,
    required_mode: Option<&str>,
    mut bridge_permissions: Option<session_contract::BridgePermissions<'_>>,
) -> Result<Value, String>
where
    R: AsyncBufRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut remaining_messages = if update_session.is_some() {
        MAX_PROMPT_CONTROL_MESSAGES
    } else {
        MAX_INTERVENING_MESSAGES
    };
    loop {
        let remaining = (MAX_INCOMING_FRAME_BYTES + 1).saturating_sub(line.len());
        let count = (&mut *read)
            .take(remaining as u64)
            .read_until(b'\n', line)
            .await
            .map_err(|_| "The installed agent response could not be read.".to_owned())?;
        if count == 0 && line.is_empty() {
            return Err("The installed agent stopped during ACP initialization.".into());
        }
        if line.len() > MAX_INCOMING_FRAME_BYTES {
            return Err("The installed agent exceeded the ACP message limit.".into());
        }
        if line.last() != Some(&b'\n') {
            return Err("The installed agent returned an incomplete ACP message.".into());
        }
        line.pop();
        if line.last() == Some(&b'\r') {
            line.pop();
        }
        let message: Value = serde_json::from_slice(line).map_err(|_| INVALID.to_owned())?;
        line.clear();
        if message["jsonrpc"] != "2.0" {
            return Err(INVALID.into());
        }

        if let Some(method) = message["method"].as_str() {
            let current_update = method == "session/update" && message.get("id").is_none()
                && update_session.is_some_and(|session| message["params"]["sessionId"].as_str() == Some(session))
                && message["params"]["update"]["sessionUpdate"].as_str()
                    .is_some_and(|kind| !kind.is_empty() && kind.len() <= MAX_AGENT_NAME_BYTES);
            // Progress for the active session is streamed, not retained as frames. Counting it
            // against control traffic can fail a healthy turn even after a tool has committed.
            if !current_update {
                remaining_messages = remaining_messages.checked_sub(1)
                    .ok_or("The installed agent sent too many control messages during ACP communication.")?;
            }
            if let (Some(bridge), Some(session)) = (&mut bridge_permissions, update_session) {
                bridge.observe(&message, session);
            }
            if current_update
                && required_mode.is_some_and(|mode| {
                    session_contract::elevated_mode(&message["params"]["update"], mode)
                })
            {
                return Err("The ACP adapter left the required restricted mode.".into());
            }
            if let Some(id) = message.get("id") {
                if !id.is_string() && !id.is_number() {
                    return Err(INVALID.into());
                }
                // This only permits delivery to our registered MCP bridge.
                // The bridge independently enforces the native effect policy.
                let reply = if method == "session/request_permission" {
                    let outcome = if cancellation.is_cancelled() {
                        json!({"outcome":"cancelled"})
                    } else {
                        bridge_permissions.as_mut().map_or_else(
                            || json!({"outcome":"cancelled"}),
                            |bridge| bridge.outcome(&message["params"], update_session),
                        )
                    };
                    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":outcome}})
                } else {
                    json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Unsupported ACP method."}})
                };
                send(write, reply).await?;
                continue;
            }
            if current_update
                && message["params"]["update"]["sessionUpdate"] == "agent_message_chunk"
                && message["params"]["update"]["content"]["type"] == "text"
            {
                if let Some(text) = message["params"]["update"]["content"]["text"].as_str() {
                    if cancellation.is_cancelled() {
                        continue;
                    }
                    if answer.len().saturating_add(text.len()) > MAX_ANSWER_BYTES {
                        return Err("The installed agent exceeded the ACP answer limit.".into());
                    }
                    answer.push_str(text);
                    on_text(text);
                }
                continue;
            }
            if method.is_empty() || method.len() > MAX_AGENT_NAME_BYTES {
                return Err(INVALID.into());
            }
            continue;
        }

        if message["id"].as_u64() != Some(expected) {
            return Err(INVALID.into());
        }
        if message.get("error").is_some() {
            return Err(if expected == 3 {
                "The installed agent rejected the ACP prompt.".into()
            } else {
                "The installed agent rejected ACP initialization or session creation.".into()
            });
        }
        return message
            .get("result")
            .filter(|result| result.is_object())
            .cloned()
            .ok_or_else(|| INVALID.into());
    }
}

#[cfg(test)]
#[path = "wire_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "restricted_tests.rs"]
mod restricted_tests;

#[cfg(test)]
#[path = "provider_session_tests.rs"]
mod provider_session_tests;
