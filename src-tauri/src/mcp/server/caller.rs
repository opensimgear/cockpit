use super::{
    mcp_tools,
    provider::{ProviderCallIds, RunIdentity},
    Principal, Server, State, Value,
};
use std::{borrow::Cow, sync::Arc};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunProvider {
    Embedded,
    ApiKey,
    ManagedAcp,
}

/// Issued by native Cockpit code and never decoded from provider or MCP input.
#[derive(Clone)]
pub(crate) struct AssistantRun {
    key: String,
    provider: RunProvider,
    identity: RunIdentity,
    cancelled: CancellationToken,
    pub(super) provider_calls: Arc<ProviderCallIds>,
}

impl AssistantRun {
    pub(crate) fn identity(&self) -> RunIdentity {
        self.identity
    }

    pub(super) fn provider(&self) -> RunProvider {
        self.provider
    }

    pub(super) async fn cancelled(&self) {
        self.cancelled.cancelled().await;
    }
}

impl PartialEq for AssistantRun {
    fn eq(&self, other: &Self) -> bool {
        self.identity == other.identity
    }
}
impl Eq for AssistantRun {}

#[derive(Clone)]
pub(super) enum Caller {
    Http(Principal),
    Assistant(AssistantRun),
}

impl From<Principal> for Caller {
    fn from(principal: Principal) -> Self {
        Self::Http(principal)
    }
}

impl From<AssistantRun> for Caller {
    fn from(run: AssistantRun) -> Self {
        Self::Assistant(run)
    }
}

impl Caller {
    pub(super) fn client_key(&self) -> Cow<'_, str> {
        match self {
            Self::Http(principal) => Cow::Owned(format!("mcp-{}", principal.id)),
            Self::Assistant(run) => Cow::Borrowed(&run.key),
        }
    }

    pub(super) fn requester(&self) -> &str {
        match self {
            Self::Http(principal) => &principal.id,
            Self::Assistant(run) => match run.provider {
                RunProvider::Embedded | RunProvider::ApiKey => "Cockpit AI assistant",
                RunProvider::ManagedAcp => "Cockpit managed agent",
            },
        }
    }
}

impl State {
    pub(super) fn permits(&self, caller: &Caller, write: bool) -> bool {
        if self.closed {
            return false;
        }
        match caller {
            Caller::Http(principal) => {
                self.store.settings.enabled
                    && self.listener.as_ref().is_some_and(|listener| {
                        listener.generation == principal.generation
                    })
                    && self.store.settings.credentials.iter().any(|credential| {
                        credential.id == principal.id
                            && credential.scope == principal.scope
                            && credential.hash == principal.credential_hash
                            && (!write || credential.scope == "write")
                    })
            }
            Caller::Assistant(run) => self.assistant_run.as_ref() == Some(run),
        }
    }
}

impl Server {
    pub(crate) fn start_assistant_run(
        &self,
        provider: RunProvider,
        provider_generation: u64,
    ) -> Result<AssistantRun, String> {
        let _transition = self.assistant_control.lock().unwrap_or_else(|p| p.into_inner());
        let previous = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if state.closed {
                return Err("Cockpit is shutting down.".into());
            }
            if !self.manager.mcp_runtime_open() {
                return Err("Cockpit is stopped for restore.".into());
            }
            state.assistant_run.take()
        };
        if let Some(previous) = previous {
            self.retire_run(previous, false);
        }
        let run_id = Uuid::new_v4();
        let run = AssistantRun {
            key: format!("{}{run_id}", mcp_tools::ASSISTANT_RUN_PREFIX),
            provider,
            identity: RunIdentity {
                run_id,
                provider_generation,
            },
            cancelled: CancellationToken::new(),
            provider_calls: Arc::default(),
        };
        let client = mcp_tools::native_client(&run.key);
        self.manager.mcp_authorize_client(&client, true);
        if !self.manager.mcp_runtime_open() {
            self.manager.mcp_retire_assistant_client(&client);
            return Err("Cockpit is stopped for restore.".into());
        }
        self.tools.start_assistant_run(&run.key);
        self.state.lock().unwrap_or_else(|p| p.into_inner()).assistant_run = Some(run.clone());
        Ok(run)
    }

    pub(crate) fn retire_assistant_run(&self, run: &AssistantRun) {
        let _transition = self.assistant_control.lock().unwrap_or_else(|p| p.into_inner());
        let retired = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            if state.assistant_run.as_ref() != Some(run) {
                return;
            }
            state.assistant_run.take()
        };
        if let Some(retired) = retired {
            self.retire_run(retired, true);
        }
    }

    pub(super) fn retire_run(&self, run: AssistantRun, cancelled: bool) {
        let client = mcp_tools::native_client(&run.key);
        self.manager.mcp_retire_assistant_client(&client);
        self.manager.observations.close_client(&client);
        self.tools.retire_assistant_run(&run.key, cancelled);
        self.dismiss_approval_review(&run.key, None);
        run.cancelled.cancel();
    }

    pub(crate) fn runtime_stopped_for_restore(&self) {
        let _transition = self.assistant_control.lock().unwrap_or_else(|p| p.into_inner());
        let run = {
            let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
            state.approved_token = None;
            state.assistant_run.take()
        };
        self.tools.retire_for_restore();
        self.dismiss_restore_reviews();
        if let Some(run) = run {
            self.retire_run(run, false);
        }
    }

    #[cfg(test)]
    pub(super) async fn execute_assistant_tool(
        self: &std::sync::Arc<Self>,
        run: &AssistantRun,
        tool: String,
        arguments: serde_json::Map<String, Value>,
    ) -> Value {
        let invocation = super::execution::Invocation::new(tool, arguments);
        self.execute_tool(run.clone().into(), invocation).await
    }

    /// Native history can reconcile an operation after its caller lost tool authority.
    pub(crate) fn assistant_operation_receipt(
        &self,
        run: &AssistantRun,
        operation: Uuid,
    ) -> Option<mcp_tools::OperationReceipt> {
        self.tools.assistant_operation_receipt(&run.key, operation)
    }
}
