use serde_json::Value;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use tauri::{Emitter, Manager, WebviewWindow};

mod jobs;
mod try_sessions;
pub(crate) mod try_worker;
pub(crate) mod uploads;
use jobs::Jobs;
use uploads::Uploads;

const LABEL: &str = "designer-compiler";
const WORKER_QUERY: &str = "designer-compiler-worker";
const CANCEL: &str = "designer-compiler-cancel";

#[derive(Default)]
pub(crate) struct Compiler {
    jobs: Arc<Jobs>,
    uploads: Uploads,
    simulations: try_sessions::TrySessions,
    desktop: Mutex<Option<tauri::AppHandle>>,
    scheduled: AtomicBool,
    loaded: AtomicBool,
    generation: AtomicU64,
}

impl Compiler {
    pub(crate) fn bind(&self, app: tauri::AppHandle) {
        *self
            .desktop
            .lock()
            .unwrap_or_else(|error| error.into_inner()) = Some(app);
    }

    fn desktop(&self) -> Result<tauri::AppHandle, String> {
        self.desktop
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .clone()
            .ok_or_else(|| "The designer compiler requires the running desktop Cockpit.".into())
    }

    pub(crate) fn handles(command: &str) -> bool {
        matches!(
            command,
            "designer_compile_start"
                | "designer_compile_status"
                | "designer_compiled_read"
                | "designer_compile_cancel"
                | "designer_compile_upload_begin"
                | "designer_compile_upload_chunk"
        )
    }

    pub(crate) fn request(
        self: &Arc<Self>,
        command: &str,
        owner: &str,
        request: &Value,
    ) -> Result<Value, String> {
        let fields: &[&str] = match command {
            "designer_compile_start" => &["input", "target"],
            "designer_compile_upload_begin" => &["byteLength", "expectedHash"],
            "designer_compile_upload_chunk" => &["uploadId", "offset", "base64"],
            "designer_compile_status" | "designer_compile_cancel" => &["compileId"],
            "designer_compiled_read" => &["artifactId", "expectedHash", "offset"],
            _ => return Err("Unknown designer compiler command.".into()),
        };
        if request.as_object().is_none_or(|object| {
            object.len() != fields.len() + 2
                || object.keys().any(|key| {
                    key != "command" && key != "clientId" && !fields.contains(&key.as_str())
                })
        }) {
            return Err("Invalid designer compiler request fields.".into());
        }
        let identity = |field: &str| {
            request[field]
                .as_str()
                .filter(|value| {
                    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == *value)
                })
                .ok_or("Provide the exact designer job or artifact UUID.")
        };
        let integer = |field: &str| {
            request[field]
                .as_u64()
                .and_then(|value| usize::try_from(value).ok())
                .ok_or("Provide a bounded designer compiler byte count or offset.")
        };
        match command {
            "designer_compile_upload_begin" => {
                let _ = self.desktop()?;
                self.uploads.begin(
                    owner,
                    integer("byteLength")?,
                    request["expectedHash"]
                        .as_str()
                        .ok_or("Provide the upload hash.")?,
                )
            }
            "designer_compile_upload_chunk" => self.uploads.append(
                owner,
                identity("uploadId")?,
                integer("offset")?,
                request["base64"]
                    .as_str()
                    .ok_or("Provide the base64-encoded upload chunk.")?,
            ),
            "designer_compile_start" => {
                let app = self.desktop()?;
                let input = if request["input"]["kind"] == "uploaded" {
                    let id = request["input"]["uploadId"]
                        .as_str()
                        .ok_or("Provide the uploaded compiler input ID.")?;
                    self.uploads.read(owner, id)?
                } else {
                    request["input"].clone()
                };
                crate::mcp_tools::validate_designer_compile_input(&input)?;
                let receipt = self.jobs.start(owner, input, request["target"].clone())?;
                self.schedule(app);
                Ok(receipt)
            }
            "designer_compile_status" => self.jobs.status(owner, identity("compileId")?),
            "designer_compiled_read" => self.jobs.read(
                owner,
                identity("artifactId")?,
                request["expectedHash"]
                    .as_str()
                    .ok_or("Provide the retained artifact hash.")?,
                integer("offset")?,
            ),
            "designer_compile_cancel" => {
                let id = identity("compileId")?;
                let receipt = self.jobs.cancel(owner, id)?;
                if receipt["state"] == "cancelled" {
                    if let Ok(app) = self.desktop() {
                        let _ = app.emit_to(LABEL, CANCEL, id);
                    }
                }
                Ok(receipt)
            }
            _ => unreachable!("command checked above"),
        }
    }

    fn schedule(self: &Arc<Self>, app: tauri::AppHandle) {
        if self.scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let compiler = self.clone();
        let worker_app = app.clone();
        if app
            .run_on_main_thread(move || {
                let development = worker_app.config().build.dev_url.clone();
                let result = tauri::WebviewWindowBuilder::new(
                    &worker_app,
                    LABEL,
                    tauri::WebviewUrl::App(format!("index.html?{WORKER_QUERY}").into()),
                )
                .on_navigation(move |url| {
                    worker_document(url, crate::local_document(url, development.as_ref()))
                })
                .visible(false)
                .skip_taskbar(true)
                .focused(false)
                .focusable(false)
                .build();
                match result {
                    Ok(window) => {
                        let compiler = compiler.clone();
                        window.on_window_event(move |event| {
                            if matches!(event, tauri::WindowEvent::Destroyed) {
                                compiler.worker_lost("The designer compiler window closed.");
                            }
                        });
                    }
                    Err(_) => compiler
                        .worker_lost("Cockpit could not start its designer compiler window."),
                }
            })
            .is_err()
        {
            self.worker_lost("Cockpit could not schedule its designer compiler window.");
        }
    }

    fn worker_lost(&self, reason: &str) {
        self.loaded.store(false, Ordering::Release);
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.scheduled.store(false, Ordering::Release);
        self.jobs.fail_pending(reason);
        self.simulations.fail_pending(reason);
    }

    pub(crate) fn page_started(&self, label: &str) {
        if label == LABEL && self.loaded.swap(true, Ordering::AcqRel) {
            self.generation.fetch_add(1, Ordering::AcqRel);
            self.jobs
                .fail_pending("The designer compiler reloaded before finishing the job.");
            self.simulations
                .fail_pending("The designer simulator reloaded before finishing the step.");
        }
    }

    pub(crate) fn retire_owner(&self, owner: &str) {
        self.uploads.retire_owner(owner);
        self.simulations.retire_owner(owner);
        let cancelled = self.jobs.retire_owner(owner);
        if !cancelled.is_empty() {
            if let Ok(app) = self.desktop() {
                for id in cancelled {
                    let _ = app.emit_to(LABEL, CANCEL, id);
                }
            }
        }
    }

    pub(crate) fn shutdown(&self) {
        self.uploads.clear();
        self.jobs.shutdown();
        self.simulations.shutdown();
        self.desktop
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .take();
    }
}

fn worker_document(url: &tauri::Url, local: bool) -> bool {
    local && matches!(url.path(), "/" | "/index.html") && url.query() == Some(WORKER_QUERY)
}

fn worker(window: &WebviewWindow) -> Result<Arc<Compiler>, String> {
    let url = window.url().map_err(|error| error.to_string())?;
    let local = crate::local_document(&url, window.app_handle().config().build.dev_url.as_ref());
    if window.label() != LABEL || !worker_document(&url, local) {
        return Err("This window cannot operate the designer compiler.".into());
    }
    Ok(window
        .state::<crate::NativeGateway>()
        .0
        .designer_compiler
        .clone())
}

#[tauri::command]
pub(crate) async fn designer_compiler_take(window: WebviewWindow) -> Result<Option<Value>, String> {
    let compiler = worker(&window)?;
    let generation = compiler.generation.load(Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        compiler
            .jobs
            .take_while(|| compiler.generation.load(Ordering::Acquire) == generation)
    })
    .await
    .map_err(|_| "The designer compiler queue stopped.".into())
}

#[tauri::command]
pub(crate) async fn designer_compiler_progress(
    window: WebviewWindow,
    id: String,
    completed: usize,
    total: usize,
) -> Result<bool, String> {
    worker(&window)?.jobs.progress(&id, completed, total)
}

#[tauri::command]
pub(crate) async fn designer_compiler_append(
    window: WebviewWindow,
    id: String,
    offset: usize,
    base64: String,
) -> Result<bool, String> {
    worker(&window)?.jobs.append(&id, offset, &base64)
}

#[tauri::command]
pub(crate) async fn designer_compiler_finish(
    window: WebviewWindow,
    id: String,
    summary: Value,
) -> Result<bool, String> {
    worker(&window)?.jobs.finish(&id, summary)
}

#[tauri::command]
pub(crate) async fn designer_compiler_fail(
    window: WebviewWindow,
    id: String,
    message: String,
) -> Result<bool, String> {
    worker(&window)?.jobs.fail(&id, &message)
}
