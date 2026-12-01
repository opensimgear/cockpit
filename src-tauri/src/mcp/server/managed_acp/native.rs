//! Explicitly selected, already-installed official ACP adapters.
//!
//! These are account-authenticated native tools, not the offline fixture's
//! AppContainer. Provider-specific restrictions are negotiated before prompting.
//! Cockpit declines host tool requests and uses no OS read sandbox here. A caller
//! may supply an ephemeral, authenticated Cockpit MCP bridge retaining the
//! existing server authority and approvals.
use super::{wire, Probe, EXIT_GRACE, REAP_TIMEOUT};
use serde::{Deserialize, Serialize};
#[cfg(not(windows))]
use std::path::Path;
use std::{ffi::OsStr, time::Duration};
use tokio::io::BufReader;
use tokio_util::sync::CancellationToken;
#[path = "discovery.rs"]
mod discovery;
#[path = "session_lifetime.rs"]
mod session_lifetime;

pub(crate) struct NativeMcpEndpoint {
    pub(crate) url: String,
    pub(crate) token: zeroize::Zeroizing<String>,
    pub(crate) scoped_name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum NativeProvider {
    Claude,
    Codex,
    Gemini,
    OpenCode,
    Pi,
}

impl NativeProvider {
    const ALL: [Self; 5] = [
        Self::Claude,
        Self::Codex,
        Self::Gemini,
        Self::OpenCode,
        Self::Pi,
    ];

    fn command(self) -> &'static str {
        match self {
            Self::Claude => "claude-agent-acp",
            Self::Codex => "codex-acp",
            Self::Gemini => "gemini",
            Self::OpenCode => "opencode",
            Self::Pi => "openma-pi-acp",
        }
    }

    fn executable(self) -> String {
        format!(
            "{}{}",
            self.command(),
            if cfg!(windows) { ".exe" } else { "" }
        )
    }

    fn package(self) -> &'static str {
        match self {
            Self::Claude => "@agentclientprotocol/claude-agent-acp",
            Self::Codex => "@agentclientprotocol/codex-acp",
            Self::Gemini => "@google/gemini-cli",
            Self::OpenCode => "opencode-ai",
            Self::Pi => "@openma/pi-acp",
        }
    }

    fn arguments(self) -> &'static [&'static str] {
        match self {
            Self::Gemini => &["--acp"],
            Self::OpenCode => &["acp"],
            _ => &[],
        }
    }

    fn mode(self) -> Option<&'static str> {
        match self {
            Self::Claude | Self::Gemini | Self::OpenCode => Some("plan"),
            Self::Codex => Some("read-only"),
            Self::Pi => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude ACP",
            Self::Codex => "Codex ACP",
            Self::Gemini => "Gemini ACP",
            Self::OpenCode => "OpenCode ACP",
            Self::Pi => "Pi ACP",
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
    executable: String,
    installed: bool,
    connection_revision: u64,
    required_mode: Option<&'static str>,
    limitation: &'static str,
}

#[tauri::command]
pub(crate) fn mcp_managed_acp_providers(
    window: tauri::WebviewWindow,
) -> Result<Vec<ProviderStatus>, String> {
    super::super::assistant::require_local(&window)?;
    Ok(NativeProvider::ALL.into_iter().map(|provider| {
        let connection = native_connection(provider);
        ProviderStatus {
            provider, title: provider.label(), executable: provider.executable(),
            installed: connection.is_some(), connection_revision: connection.map(|value| value.0).unwrap_or_default(),
            required_mode: provider.mode(),
            limitation: "Uses the adapter's configured login and provider network. Cockpit requires restricted agent settings and declines native host tool requests. The adapter runs under your account. Cockpit permissions apply to Cockpit tool calls.",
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
    model: Option<&str>,
) -> Result<Probe, String> {
    talk_native(
        provider,
        expected_revision,
        Some(prompt),
        cancellation,
        on_text,
        mcp,
        model.map_or(super::model::Selection::Default, super::model::Selection::Exact),
        mcp.is_none().then_some(Duration::from_secs(120)),
    )
    .await
}

pub(crate) async fn ask_validation_native(
    provider: NativeProvider,
    expected_revision: u64,
    prompt: &str,
    cancellation: &CancellationToken,
    model: Option<&str>,
) -> Result<Probe, String> {
    talk_native(
        provider,
        expected_revision,
        Some(prompt),
        cancellation,
        |_| {},
        None,
        model.map_or(super::model::Selection::Lightweight, super::model::Selection::Exact),
        Some(Duration::from_secs(25)),
    )
    .await
}

pub(crate) async fn discover_models(
    provider: NativeProvider,
    expected_revision: u64,
) -> Result<super::ModelCatalogue, String> {
    talk_native(provider, expected_revision, None, &CancellationToken::new(), |_| {}, None,
        super::model::Selection::Default, None)
        .await
        .map(|probe| probe.model_catalogue.unwrap_or_default())
}

async fn talk_native(
    provider: NativeProvider,
    expected_revision: u64,
    prompt: Option<&str>,
    cancellation: &CancellationToken,
    on_text: impl FnMut(&str),
    mcp: Option<&NativeMcpEndpoint>,
    model: super::model::Selection<'_>,
    prompt_timeout: Option<Duration>,
) -> Result<Probe, String> {
    if let Some(prompt) = prompt {
        validate_native_prompt(prompt)?;
    }
    let launch = discovery::installed(provider).ok_or_else(|| format!(
        "Install {} and sign in first. Cockpit looks for {} on PATH or in a supported local npm installation.",
        provider.package(),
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
    let mut launch_arguments = launch.arguments;
    if let (NativeProvider::Gemini, Some(endpoint)) = (provider, mcp) {
        let policy = workspace.path().join("cockpit-mcp.toml");
        // Plan mode keeps host tools restricted. Only the exact private MCP
        // server delegates tool authorization to Cockpit's bridge.
        std::fs::write(&policy, format!(
            "[[rule]]\ntoolName = \"*\"\nmcpName = \"{}\"\ndecision = \"allow\"\npriority = 100\nmodes = [\"plan\"]\n",
            endpoint.scoped_name,
        )).map_err(|_| "Cockpit could not prepare the Gemini MCP policy.")?;
        launch_arguments.extend([
            "--policy".into(),
            policy,
            "--allowed-mcp-server-names".into(),
            endpoint.scoped_name.clone().into(),
        ]);
    }
    let arguments: Vec<&OsStr> = launch_arguments
        .iter()
        .map(|path| path.as_os_str())
        .collect();
    #[cfg(windows)]
    let mut child =
        super::windows_child::spawn_native(&launch.executable, &arguments, workspace.path())?;
    #[cfg(not(windows))]
    let mut child = spawn_native(&launch.executable, &arguments, workspace.path())?;
    let result = match (child.stdout.take(), child.stdin.take()) {
        (Some(reader), Some(writer)) => {
            let (started, ready) = tokio::sync::oneshot::channel();
            session_lifetime::wait_session(
                wire::check_session(
                    BufReader::new(reader),
                    writer,
                    workspace.path(),
                    prompt,
                    cancellation,
                    on_text,
                    provider.mode(),
                    mcp,
                    model,
                    Some(provider),
                    Some(started),
                ),
                ready,
                prompt_timeout,
            )
            .await
        }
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
        "GEMINI_API_KEY",
        "GOOGLE_API_KEY",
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
        assert_eq!(NativeProvider::Claude.mode(), Some("plan"));
        assert_eq!(NativeProvider::Codex.mode(), Some("read-only"));
        assert_eq!(NativeProvider::Gemini.arguments(), &["--acp"]);
        assert_eq!(NativeProvider::OpenCode.arguments(), &["acp"]);
        assert_eq!(NativeProvider::Pi.mode(), None);
        for provider in NativeProvider::ALL {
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
