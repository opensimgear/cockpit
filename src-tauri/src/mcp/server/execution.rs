use super::{mcp_tools, Arc, Caller, Duration, Server, Value, RESPONSE_LIMIT};
use serde_json::Map;

pub(super) struct Invocation {
    name: String,
    arguments: Value,
    approval: ApprovalPolicy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ApprovalPolicy {
    Native,
    AutoFlagged,
    Automatic,
}

impl Invocation {
    pub(super) fn new(name: String, arguments: Map<String, Value>) -> Self {
        Self {
            name,
            arguments: Value::Object(arguments),
            approval: ApprovalPolicy::Native,
        }
    }

    pub(super) fn requires_write(&self) -> bool {
        mcp_tools::is_mutation(&self.name)
    }

    pub(super) fn is_urgent(&self) -> bool {
        mcp_tools::is_urgent(&self.name)
    }

    pub(super) fn with_approval(mut self, approval: ApprovalPolicy) -> Self {
        self.approval = approval;
        self
    }
}

impl Server {
    pub(super) async fn execute_tool(
        self: &Arc<Self>,
        caller: Caller,
        invocation: Invocation,
    ) -> Value {
        let queue = if invocation.is_urgent() {
            &self.urgent
        } else {
            &self.calls
        };
        let Ok(permit) = queue.clone().try_acquire_owned() else {
            return mcp_tools::failure(
                "busy",
                "Cockpit is serving the maximum concurrent requests. Retry this operationId later.",
                true,
            );
        };
        let operation_id = invocation.arguments.get("operationId").cloned();
        let server = self.clone();
        let work = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            bounded(server.dispatch_tool(caller, invocation))
        });
        await_native_work(work, operation_id, Duration::from_secs(130)).await
    }

    fn dispatch_tool(self: &Arc<Self>, caller: Caller, invocation: Invocation) -> Value {
        if !self.caller_authorized(&caller, invocation.requires_write()) {
            return mcp_tools::failure(
                "access_denied",
                "The requester is no longer authorized to dispatch tools.",
                false,
            );
        }
        let Invocation { name, arguments, approval } = invocation;
        if !self.manager.mcp_runtime_open()
            && mcp_tools::is_mutation(&name)
            && !matches!(
                name.as_str(),
                "storage_restore" | "storage_restart" | "operation_cancel"
            )
        {
            return mcp_tools::runtime_stopped();
        }
        if let Some(action) = mcp_tools::ApprovalAction::for_call(&name, &arguments) {
            let approval = if matches!(&caller, Caller::Assistant(run)
                if run.provider() == super::RunProvider::ManagedAcp && run.owner().is_none()) {
                approval
            } else {
                ApprovalPolicy::Native
            };
            return self.request_approval_with_policy(caller, action, arguments, approval);
        }
        let cancelled_operation = (name == "operation_cancel")
            .then(|| arguments["operationId"].as_str().map(str::to_owned))
            .flatten();
        let client = caller.client_key();
        let reply = self
            .tools
            .call_with_authority(&name, arguments, &client, || {
                let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
                self.refresh_credentials(&mut state)?;
                if !state.permits(&caller, true) {
                    return Err("The requester can no longer change assistant settings.".into());
                }
                Ok(state)
            });
        if let Some(operation) =
            cancelled_operation.filter(|_| reply["data"]["state"] == "cancelled")
        {
            self.dismiss_approval_review(&client, Some(&operation));
        }
        reply
    }
}

pub(super) fn bounded(value: Value) -> Value {
    if serde_json::to_vec(&value).map_or(true, |bytes| bytes.len() > RESPONSE_LIMIT / 2) {
        mcp_tools::failure(
            "response_limit",
            "Result exceeds 2 MiB. Use a smaller catalogue/inspection page.",
            false,
        )
    } else {
        value
    }
}

pub(super) fn operation_error(code: &str, message: &str, operation_id: Option<Value>) -> Value {
    let mut value = mcp_tools::failure(code, message, false);
    if let Some(id) = operation_id.filter(Value::is_string) {
        value["operationId"] = id;
    }
    value
}

async fn await_native_work(
    work: tokio::task::JoinHandle<Value>,
    operation_id: Option<Value>,
    deadline: Duration,
) -> Value {
    match tokio::time::timeout(deadline, work).await {
        Ok(Ok(value)) => value,
        Ok(Err(_)) => operation_error(
            "native_failure",
            "Native task failed. Inspect current state before retrying.",
            operation_id,
        ),
        Err(_) => operation_error(
            "outcome_pending",
            "Native work may still complete. Reconcile this operationId or activation status; do not repeat with a new operationId.",
            operation_id,
        ),
    }
}

#[cfg(test)]
#[path = "execution_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "transport_timeout_tests.rs"]
mod timeout_tests;
