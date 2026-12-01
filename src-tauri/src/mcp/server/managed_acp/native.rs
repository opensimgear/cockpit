//! Explicitly selected, already-installed official ACP adapters.
//!
//! These are account-authenticated native tools, not the offline fixture's
//! AppContainer. Their read-only/plan mode is required before prompting, but
//! is not a host filesystem read sandbox. No client filesystem or terminal
//! capabilities are exposed, and ACP permission requests are denied. A caller
//! may supply an ephemeral, authenticated Cockpit MCP bridge retaining the
//! existing server authority and approvals.
use super::{wire, Probe, EXIT_GRACE, REAP_TIMEOUT};
use serde::{Deserialize, Serialize};
#[cfg(not(windows))]
use std::path::Path;
use std::{ffi::OsStr, time::Duration};
use tokio::{io::BufReader, time};
use tokio_util::sync::CancellationToken;
#[path = "discovery.rs"]
mod discovery;

pub(crate) struct NativeMcpEndpoint {
    pub(crate) url: String,
    pub(crate) token: zeroize::Zeroizing<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum NativeProvider {
    Claude,
    Codex,
}

impl NativeProvider {
    fn executable(self) -> &'static str {
        match (self, cfg!(windows)) {
            (Self::Claude, true) => "claude-agent-acp.exe",
            (Self::Codex, true) => "codex-acp.exe",
            (Self::Claude, false) => "claude-agent-acp",
            (Self::Codex, false) => "codex-acp",
        }
    }

    fn mode(self) -> &'static str {
        match self {
            Self::Claude => "plan",
            Self::Codex => "read-only",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude ACP",
            Self::Codex => "Codex ACP",
        }
    }
}

/// Discovery means installed, not authenticated or successfully connected.
pub(crate) fn native_connection(provider: NativeProvider) -> Option<(u64, String)> {
    let launch = discovery::installed(provider)?;
    Some((launch.revision()?, provider.label().into()))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderStatus {
    provider: NativeProvider,
    title: &'static str,
    executable: &'static str,
    installed: bool,
    connection_revision: u64,
    required_mode: &'static str,
    limitation: &'static str,
}

#[tauri::command]
pub(crate) fn mcp_managed_acp_providers(
    window: tauri::WebviewWindow,
) -> Result<Vec<ProviderStatus>, String> {
    super::super::assistant::require_local(&window)?;
    Ok([NativeProvider::Claude, NativeProvider::Codex].into_iter().map(|provider| {
        let connection = native_connection(provider);
        ProviderStatus {
            provider, title: provider.label(), executable: provider.executable(),
            installed: connection.is_some(), connection_revision: connection.map(|value| value.0).unwrap_or_default(),
            required_mode: provider.mode(),
            limitation: "Uses the adapter's configured login and provider network. Plan/read-only mode is required; native reads are not isolated by Cockpit. Client file and terminal capabilities are not exposed. ACP permission requests are denied; Cockpit tools retain their existing approvals.",
        }
    }).collect())
}

pub(crate) async fn ask_native(
    provider: NativeProvider,
    expected_revision: u64,
    prompt: &str,
    cancellation: &CancellationToken,
    on_text: impl FnMut(&str),
    mcp: Option<&NativeMcpEndpoint>,
) -> Result<Probe, String> {
    talk_native(
        provider,
        expected_revision,
        prompt,
        cancellation,
        on_text,
        mcp,
        false,
    )
    .await
}

pub(crate) async fn ask_validation_native(
    provider: NativeProvider,
    expected_revision: u64,
    prompt: &str,
    cancellation: &CancellationToken,
) -> Result<Probe, String> {
    talk_native(
        provider,
        expected_revision,
        prompt,
        cancellation,
        |_| {},
        None,
        true,
    )
    .await
}

async fn talk_native(
    provider: NativeProvider,
    expected_revision: u64,
    prompt: &str,
    cancellation: &CancellationToken,
    on_text: impl FnMut(&str),
    mcp: Option<&NativeMcpEndpoint>,
    validate: bool,
) -> Result<Probe, String> {
    validate_native_prompt(prompt)?;
    let launch = discovery::installed(provider).ok_or_else(|| format!(
        "Install the official @agentclientprotocol/{} adapter and sign in first. Cockpit accepts {} on PATH or the official npm package with node.exe; shell wrappers are never executed.",
        match provider { NativeProvider::Claude => "claude-agent-acp", NativeProvider::Codex => "codex-acp" },
        provider.executable(),
    ))?;
    if launch.revision() != Some(expected_revision) {
        return Err("The installed ACP adapter changed. Refresh assistant settings first.".into());
    }
    if cancellation.is_cancelled() {
        return Err("The ACP operation was cancelled.".into());
    }
    let workspace = tempfile::Builder::new()
        .prefix("osg-native-acp-")
        .tempdir()
        .map_err(|_| "Cockpit could not create the ACP working directory.")?;
    let arguments: Vec<&OsStr> = launch
        .arguments
        .iter()
        .map(|path| path.as_os_str())
        .collect();
    #[cfg(windows)]
    let mut child =
        super::windows_child::spawn_native(&launch.executable, &arguments, workspace.path())?;
    #[cfg(not(windows))]
    let mut child = spawn_native(&launch.executable, &arguments, workspace.path())?;
    let result = match (child.stdout.take(), child.stdin.take()) {
        (Some(reader), Some(writer)) => time::timeout(
            Duration::from_secs(if validate { 25 } else { 120 }),
            wire::check_session(
                BufReader::new(reader),
                writer,
                workspace.path(),
                Some(prompt),
                cancellation,
                on_text,
                Some(provider.mode()),
                mcp,
                validate.then_some(provider),
            ),
        )
        .await
        .unwrap_or_else(|_| Err("The ACP agent did not finish its prompt turn in time.".into())),
        _ => Err("Cockpit could not open the ACP agent's standard streams.".into()),
    };
    if child.wait_for(EXIT_GRACE).await != Ok(true) {
        child.terminate();
        if !child.wait_for(REAP_TIMEOUT).await? {
            return Err("Cockpit timed out waiting for the ACP agent to exit.".into());
        }
    }
    result
}

fn validate_native_prompt(prompt: &str) -> Result<(), String> {
    // Adapter slash commands include login, plugins and configuration changes;
    // those workflows are deliberately outside the assistant chat surface.
    if prompt.trim_start().starts_with('/') {
        return Err(
            "ACP adapter commands are unavailable in Cockpit. Send a text question instead.".into(),
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn spawn_native(
    executable: &Path,
    arguments: &[&OsStr],
    cwd: &Path,
) -> Result<super::AgentChild, String> {
    use std::process::Stdio;
    let mut command = tokio::process::Command::new(executable);
    command.process_group(0);
    command.env_clear();
    for name in [
        "HOME",
        "PATH",
        "TMPDIR",
        "ANTHROPIC_API_KEY",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
    ] {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    let mut process = command
        .args(arguments)
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Cockpit could not start the installed ACP adapter.")?;
    let process_group = process.id();
    Ok(super::AgentChild {
        stdin: process.stdin.take(),
        stdout: process.stdout.take(),
        process,
        process_group,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn providers_have_fixed_executables_and_required_restricted_modes() {
        assert_eq!(NativeProvider::Claude.mode(), "plan");
        assert_eq!(NativeProvider::Codex.mode(), "read-only");
        for provider in [NativeProvider::Claude, NativeProvider::Codex] {
            assert!(!provider.executable().contains(['/', '\\', ' ']));
            assert_eq!(
                serde_json::from_value::<NativeProvider>(serde_json::to_value(provider).unwrap())
                    .unwrap(),
                provider
            );
        }
    }

    #[test]
    fn adapter_management_commands_are_not_forwarded_as_prompts() {
        assert!(validate_native_prompt(" /plugin install something").is_err());
        assert!(validate_native_prompt("\n/logout").is_err());
        assert!(validate_native_prompt("Explain the / character").is_ok());
    }
}
