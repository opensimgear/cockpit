//! ACP subprocess startup and bounded connection checks.
use serde::Serialize;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{io::BufReader, process::Command, sync::Semaphore, time};

mod wire;

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const EXIT_GRACE: Duration = Duration::from_millis(200);
const REAP_TIMEOUT: Duration = Duration::from_secs(2);
static PROBE_SLOT: Semaphore = Semaphore::const_new(1);

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Probe {
    protocol_version: u32,
    agent_name: Option<String>,
}

async fn probe(executable: &Path, arguments: &[&OsStr]) -> Result<Probe, String> {
    let workspace = tempfile::Builder::new()
        .prefix("osg-acp-")
        .tempdir()
        .map_err(|_| "Cockpit could not create the ACP working directory.")?;
    let cwd = workspace.path();
    let mut command = Command::new(executable);
    command
        .args(arguments)
        .current_dir(cwd)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        for name in ["SystemRoot", "WINDIR"] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
    }

    let mut child = command.spawn().map_err(|_| "Cockpit could not start the ACP agent.")?;
    let result = match (child.stdout.take(), child.stdin.take()) {
        (Some(reader), Some(writer)) => time::timeout(
            CONNECT_TIMEOUT,
            wire::check(BufReader::new(reader), writer, cwd),
        )
        .await
        .unwrap_or_else(|_| Err("The ACP agent did not finish its connection check in time.".into())),
        _ => Err("Cockpit could not open the ACP agent's standard streams.".into()),
    };

    if !matches!(time::timeout(EXIT_GRACE, child.wait()).await, Ok(Ok(_))) {
        let _ = child.start_kill();
        time::timeout(REAP_TIMEOUT, child.wait())
            .await
            .map_err(|_| "Cockpit timed out waiting for the ACP agent to exit.")?
            .map_err(|_| "Cockpit could not wait for the ACP agent to exit.")?;
    }
    result
}

fn fixture_path(variable: &str) -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os(variable)?);
    (path.is_absolute() && path.is_file()).then_some(path)
}

#[tauri::command]
pub async fn mcp_managed_acp_probe(window: tauri::WebviewWindow) -> Result<Probe, String> {
    super::ollama::require_local(&window)?;
    if !cfg!(debug_assertions) {
        return Err("The managed ACP connection fixture requires a development build.".into());
    }
    // Both paths come from the operator launching the dev app. The WebView
    // and MCP clients have no API for choosing executables or arguments.
    let executable = fixture_path("OSG_DEV_ACP_EXECUTABLE")
        .ok_or("Configure an absolute executable for the managed ACP connection fixture.")?;
    #[cfg(windows)]
    if !executable.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("exe")) {
        return Err("Choose an executable file for the managed ACP connection fixture.".into());
    }
    let script = fixture_path("OSG_DEV_ACP_SCRIPT")
        .ok_or("Configure an absolute script path for the managed ACP connection fixture.")?;
    let _permit = PROBE_SLOT.try_acquire().map_err(|_| "An ACP connection check is already running.")?;
    probe(&executable, &[script.as_os_str()]).await
}
