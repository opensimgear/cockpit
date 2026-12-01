use super::*;

impl Compiler {
    pub(crate) fn handles_try(command: &str) -> bool {
        matches!(
            command,
            "designer_try_begin" | "designer_try_step" | "designer_try_end"
        )
    }

    pub(crate) fn try_request<G>(
        self: &Arc<Self>,
        command: &str,
        owner: &str,
        request: &Value,
        authorize: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let text = |field: &str| {
            request[field]
                .as_str()
                .ok_or("Provide the simulator identity or hash.")
        };
        let identity = |field: &str| {
            text(field).and_then(|value| {
                uuid::Uuid::parse_str(value)
                    .ok()
                    .filter(|id| id.to_string() == value)
                    .map(|_| value)
                    .ok_or("Provide a canonical simulator UUID.")
            })
        };
        let number = |field: &str| {
            request[field]
                .as_u64()
                .ok_or("Provide the exact simulator sequence and clock advance.")
        };
        match command {
            "designer_try_begin" => {
                let artifact = self.jobs.simulation_artifact(
                    owner,
                    identity("artifactId")?,
                    text("expectedHash")?,
                )?;
                self.schedule(self.desktop()?);
                self.simulations
                    .begin(owner, artifact, request["pageId"].as_str(), authorize)
            }
            "designer_try_step" => {
                self.schedule(self.desktop()?);
                self.simulations.step(
                    owner,
                    identity("tryId")?,
                    number("expectedSequence")?,
                    request["events"].clone(),
                    number("advanceMs")?,
                    authorize,
                )
            }
            "designer_try_end" => {
                let _authorized = authorize()?;
                self.simulations.end(owner, identity("tryId")?)
            }
            _ => Err("Unknown designer simulator command.".into()),
        }
    }
}

#[tauri::command]
pub(crate) async fn designer_try_take(window: WebviewWindow) -> Result<Option<Value>, String> {
    let compiler = worker(&window)?;
    let generation = compiler.generation.load(Ordering::Acquire);
    tauri::async_runtime::spawn_blocking(move || {
        compiler
            .simulations
            .take_while(|| compiler.generation.load(Ordering::Acquire) == generation)
    })
    .await
    .map_err(|_| "The designer simulator queue stopped.".into())
}

#[tauri::command]
pub(crate) async fn designer_try_finish(
    window: WebviewWindow,
    id: String,
    snapshot: Value,
    result: Value,
) -> Result<bool, String> {
    worker(&window)?.simulations.finish(&id, snapshot, result)
}

#[tauri::command]
pub(crate) async fn designer_try_fail(
    window: WebviewWindow,
    id: String,
    message: String,
) -> Result<bool, String> {
    worker(&window)?.simulations.fail(&id, &message)
}
