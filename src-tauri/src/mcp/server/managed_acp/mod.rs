//! ACP subprocess startup, bounded connection checks, and fixture prompt turns.
use serde::Serialize;
use std::{
    ffi::OsStr,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use tokio::{io::BufReader, time};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

mod model;
pub(crate) use model::ModelCatalogue;
mod native;
#[cfg(windows)]
mod windows_child;
#[cfg(windows)]
mod windows_container;
mod wire;
pub(super) const MAX_PROMPT_BYTES: usize = wire::MAX_PROMPT_BYTES;
pub(crate) use native::{
    __cmd__mcp_managed_acp_providers, __tauri_command_name_mcp_managed_acp_providers,
    mcp_managed_acp_providers,
};
pub(crate) use native::{ask_native, ask_validation_native, discover_models, native_connection, NativeMcpEndpoint, NativeProvider};

#[cfg(windows)]
struct AgentChild {
    stdin: Option<tokio::fs::File>,
    stdout: Option<tokio::fs::File>,
    process: std::sync::Arc<std::os::windows::io::OwnedHandle>,
    job: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
impl AgentChild {
    async fn wait_for(&mut self, duration: Duration) -> Result<bool, String> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::{
            Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::Threading::WaitForSingleObject,
        };
        let process = self.process.clone();
        let timeout = duration.as_millis().min(u128::from(u32::MAX - 1)) as u32;
        tokio::task::spawn_blocking(move || {
            // The owned handle remains live through the bounded wait.
            match unsafe { WaitForSingleObject(process.as_raw_handle(), timeout) } {
                WAIT_OBJECT_0 => Ok(true),
                WAIT_TIMEOUT => Ok(false),
                _ => Err("Cockpit could not wait for the ACP agent to exit.".into()),
            }
        })
        .await
        .map_err(|_| "The ACP process wait worker stopped.")?
    }

    fn terminate(&mut self) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::JobObjects::TerminateJobObject;
        // The job is exclusively owned by this exact probe.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }
}

#[cfg(not(windows))]
struct AgentChild {
    stdin: Option<tokio::process::ChildStdin>,
    stdout: Option<tokio::process::ChildStdout>,
    process: tokio::process::Child,
    process_group: Option<u32>,
}

#[cfg(not(windows))]
impl AgentChild {
    async fn wait_for(&mut self, duration: Duration) -> Result<bool, String> {
        match time::timeout(duration, self.process.wait()).await {
            Ok(Ok(_)) => Ok(true),
            Err(_) => Ok(false),
            Ok(Err(_)) => Err("Cockpit could not wait for the ACP agent to exit.".into()),
        }
    }

    fn terminate(&mut self) {
        if let Some(group) = self.process_group {
            // Native adapters and their children share a session-owned group.
            unsafe { libc::kill(-(group as i32), libc::SIGKILL) };
        }
        let _ = self.process.start_kill();
    }
}

#[cfg(not(windows))]
impl Drop for AgentChild {
    fn drop(&mut self) {
        if let Some(group) = self.process_group {
            unsafe { libc::kill(-(group as i32), libc::SIGKILL) };
        }
    }
}

#[cfg(not(windows))]
fn spawn(executable: &Path, arguments: &[&OsStr], cwd: &Path) -> Result<AgentChild, String> {
    use std::process::Stdio;
    let mut process = tokio::process::Command::new(executable)
        .args(arguments)
        .current_dir(cwd)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Cockpit could not start the ACP agent.")?;
    Ok(AgentChild {
        stdin: process.stdin.take(),
        stdout: process.stdout.take(),
        process,
        process_group: None,
    })
}

#[cfg(windows)]
use windows_child::spawn;

#[cfg(windows)]
fn prepare_workspace(
    root: &Path,
    container: &windows_container::Container,
) -> Result<(PathBuf, PathBuf), String> {
    let runtime = root.join("runtime");
    let session = root.join("session");
    for path in [&runtime, &session] {
        std::fs::create_dir(path).map_err(|_| "Cockpit could not stage the ACP workspace.")?;
    }
    container.grant_read(root, true)?;
    container.grant_read(&runtime, true)?;
    container.grant_workspace(&session)?;
    Ok((runtime, session))
}

#[cfg(windows)]
fn stage_runtime_file(
    input: &Path,
    output: &Path,
    container: &windows_container::Container,
) -> Result<(), String> {
    std::fs::copy(input, output).map_err(|_| "Cockpit could not stage the ACP fixture runtime.")?;
    container.grant_read(output, false)
}

#[cfg(windows)]
fn spawn_fixture(
    executable: &Path,
    script: &Path,
    root: &Path,
    container: &windows_container::Container,
) -> Result<(AgentChild, PathBuf), String> {
    use std::os::windows::fs::MetadataExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
    let observations = script
        .parent()
        .ok_or("The ACP fixture has no parent directory.")?
        .join("observations");
    let metadata = std::fs::symlink_metadata(&observations)
        .map_err(|_| "Create the ACP fixture observations directory first.")?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("The ACP fixture observations path must be a regular directory.".into());
    }
    let (runtime, session) = prepare_workspace(root, container)?;
    let fixture_executable = runtime.join("agent.exe");
    let fixture_script = runtime.join("fixture.mjs");
    stage_runtime_file(executable, &fixture_executable, container)?;
    stage_runtime_file(script, &fixture_script, container)?;
    container.grant_workspace(&observations)?;
    // The Node fixture can open the staged script directly. Its usual
    // realpath walk would require access to directories outside the grant.
    let child = spawn(
        &fixture_executable,
        &[
            OsStr::new("--preserve-symlinks-main"),
            fixture_script.as_os_str(),
            OsStr::new("--fixture-io"),
            observations.as_os_str(),
        ],
        &session,
        container,
    )?;
    Ok((child, session))
}

#[cfg(all(test, windows))]
#[tokio::test]
async fn windows_native_launcher_owns_stdio_and_waits_for_exit() {
    use tokio::io::AsyncReadExt;
    let executable =
        PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/hostname.exe");
    let workspace = tempfile::tempdir().unwrap();
    let mut child = windows_child::spawn_native(&executable, &[], workspace.path()).unwrap();
    let mut output = String::new();
    time::timeout(
        REAP_TIMEOUT,
        child.stdout.take().unwrap().read_to_string(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!output.trim().is_empty());
    assert!(child.wait_for(REAP_TIMEOUT).await.unwrap());
}

#[cfg(all(test, windows))]
#[tokio::test]
async fn windows_agent_launcher_pipes_output_and_waits_for_exit() {
    use tokio::io::AsyncReadExt;
    let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
    let workspace = tempfile::tempdir().unwrap();
    let container = windows_container::Container::new().unwrap();
    let (runtime, session) = prepare_workspace(workspace.path(), &container).unwrap();
    let executable = runtime.join("hostname.exe");
    stage_runtime_file(&system.join("hostname.exe"), &executable, &container).unwrap();
    let mut child = spawn(&executable, &[], &session, &container).unwrap();
    let mut output = String::new();
    time::timeout(
        REAP_TIMEOUT,
        child.stdout.take().unwrap().read_to_string(&mut output),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(!output.trim().is_empty());
    assert!(child.wait_for(REAP_TIMEOUT).await.unwrap());
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const PROMPT_TIMEOUT: Duration = Duration::from_secs(30);
const EXIT_GRACE: Duration = Duration::from_millis(200);
const REAP_TIMEOUT: Duration = Duration::from_secs(2);
static ACTIVE_PROBE: Mutex<Option<ActiveProbe>> = Mutex::new(None);

struct ActiveProbe {
    request: Option<Uuid>,
    cancellation: CancellationToken,
}

struct ProbeLease(CancellationToken);

impl ProbeLease {
    fn acquire(request: Option<Uuid>) -> Result<Self, String> {
        let mut active = ACTIVE_PROBE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if active.is_some() {
            return Err("An ACP connection check is already running.".into());
        }
        let cancellation = CancellationToken::new();
        *active = Some(ActiveProbe {
            request,
            cancellation: cancellation.clone(),
        });
        Ok(Self(cancellation))
    }

    fn settle(&self) {
        let mut active = ACTIVE_PROBE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if let Some(active) = &mut *active {
            active.request = None;
        }
    }
}

impl Drop for ProbeLease {
    fn drop(&mut self) {
        *ACTIVE_PROBE
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = None;
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Probe {
    pub(crate) protocol_version: u32,
    pub(crate) agent_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) answer: Option<PromptAnswer>,
    #[serde(skip)]
    pub(crate) model_catalogue: Option<ModelCatalogue>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PromptAnswer {
    pub(crate) text: String,
    pub(crate) stop_reason: String,
}

async fn probe(
    executable: &Path,
    script: &Path,
    prompt: Option<&str>,
    on_text: Option<tauri::ipc::Channel<String>>,
    lease: &ProbeLease,
) -> Result<Probe, String> {
    let workspace = tempfile::Builder::new()
        .prefix("osg-acp-")
        .tempdir()
        .map_err(|_| "Cockpit could not create the ACP working directory.")?;
    #[cfg(windows)]
    let container = windows_container::Container::new()?;
    #[cfg(windows)]
    let (mut child, cwd) = spawn_fixture(executable, script, workspace.path(), &container)?;
    #[cfg(windows)]
    let cwd = cwd.as_path();
    #[cfg(not(windows))]
    let cwd = workspace.path();
    #[cfg(not(windows))]
    let mut child = spawn(executable, &[script.as_os_str()], cwd)?;
    let (timeout, timeout_error) = if prompt.is_some() {
        (
            PROMPT_TIMEOUT,
            "The ACP agent did not finish its prompt turn in time.",
        )
    } else {
        (
            CONNECT_TIMEOUT,
            "The ACP agent did not finish its connection check in time.",
        )
    };
    let result = match (child.stdout.take(), child.stdin.take()) {
        (Some(reader), Some(writer)) => time::timeout(
            timeout,
            wire::check(
                BufReader::new(reader),
                writer,
                cwd,
                prompt,
                &lease.0,
                |chunk| {
                    if let Some(channel) = on_text.as_ref().filter(|_| !lease.0.is_cancelled()) {
                        let _ = channel.send(chunk.to_owned());
                    }
                },
            ),
        )
        .await
        .unwrap_or_else(|_| Err(timeout_error.into())),
        _ => Err("Cockpit could not open the ACP agent's standard streams.".into()),
    };
    lease.settle();

    if child.wait_for(EXIT_GRACE).await != Ok(true) {
        child.terminate();
        if !child.wait_for(REAP_TIMEOUT).await? {
            return Err("Cockpit timed out waiting for the ACP agent to exit.".into());
        }
    }
    result
}

fn fixture_path(variable: &str) -> Option<PathBuf> {
    let path = PathBuf::from(std::env::var_os(variable)?);
    (path.is_absolute() && path.is_file()).then_some(path)
}

fn require_fixture_window(window: &tauri::WebviewWindow) -> Result<(), String> {
    super::assistant::require_local(window)?;
    if !cfg!(debug_assertions) {
        return Err("The managed ACP connection fixture requires a development build.".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn mcp_managed_acp_probe(
    window: tauri::WebviewWindow,
    provider: Option<NativeProvider>,
    prompt: Option<String>,
    on_text: Option<tauri::ipc::JavaScriptChannelId>,
    request_id: Option<Uuid>,
) -> Result<Probe, String> {
    if let Some(provider) = provider {
        super::assistant::require_local(&window)?;
        let prompt = prompt
            .as_deref()
            .map(str::trim)
            .unwrap_or("Reply with a short connection confirmation.");
        super::assistant::validate_prompt(prompt)?;
        let channel: Option<tauri::ipc::Channel<String>> =
            on_text.map(|id| id.channel_on(window.as_ref().clone()));
        let lease = ProbeLease::acquire(request_id)?;
        let revision = native_connection(provider)
            .map(|value| value.0)
            .unwrap_or_default();
        return ask_native(
            provider,
            revision,
            prompt,
            &lease.0,
            |chunk| {
                if let Some(channel) = &channel {
                    let _ = channel.send(chunk.to_owned());
                }
            },
            None,
            None,
        )
        .await;
    }
    require_fixture_window(&window)?;
    // Both paths come from the operator launching the dev app. The WebView
    // and MCP clients have no API for choosing executables or arguments.
    let executable = fixture_path("OSG_DEV_ACP_EXECUTABLE")
        .ok_or("Configure an absolute executable for the managed ACP connection fixture.")?;
    #[cfg(windows)]
    if !executable
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
    {
        return Err("Choose an executable file for the managed ACP connection fixture.".into());
    }
    let script = fixture_path("OSG_DEV_ACP_SCRIPT")
        .ok_or("Configure an absolute script path for the managed ACP connection fixture.")?;
    let prompt = prompt.as_deref().map(str::trim);
    if let Some(prompt) = prompt {
        super::assistant::validate_prompt(prompt)?;
    }
    let on_text = on_text.map(|id| id.channel_on(window.as_ref().clone()));
    let lease = ProbeLease::acquire(prompt.and(request_id))?;
    probe(&executable, &script, prompt, on_text, &lease).await
}

#[tauri::command]
pub fn mcp_managed_acp_stop(
    window: tauri::WebviewWindow,
    request_id: Uuid,
) -> Result<bool, String> {
    super::assistant::require_local(&window)?;
    let active = ACTIVE_PROBE
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(active) = active
        .as_ref()
        .filter(|active| active.request == Some(request_id))
    {
        active.cancellation.cancel();
        return Ok(true);
    }
    Ok(false)
}
