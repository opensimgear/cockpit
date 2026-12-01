//! Native tool catalogue and callback boundary for provider adapters.
use super::{execution::Invocation, mcp_tools, Arc, AssistantRun, Caller, Server, Value};
use serde::Serialize;
use serde_json::Map;
use std::{collections::BTreeSet, sync::Mutex};
use uuid::Uuid;

const TOOL_PAGE_SIZE: usize = 12;
const MAX_CALLS_PER_RUN: usize = 256;
const MAX_URGENT_CALLS_PER_RUN: usize = 16;
const MAX_IDENTIFIER_BYTES: usize = 128;
const MAX_INDEX_DESCRIPTION_CHARS: usize = 240;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RunIdentity {
    pub(crate) run_id: Uuid,
    pub(crate) provider_generation: u64,
}

pub(crate) struct ProviderToolCall {
    pub(crate) call_id: String,
    pub(crate) name: String,
    pub(crate) arguments: Map<String, Value>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderToolResult {
    pub(crate) run: RunIdentity,
    pub(crate) call_id: String,
    pub(crate) result: Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum ProviderToolError {
    Retired,
    InvalidCatalogueQuery,
    UnknownTool,
    InvalidCall,
    Duplicate,
    Capacity,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CatalogueEntry {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) read_only: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CataloguePage {
    pub(crate) tools: Vec<CatalogueEntry>,
    pub(crate) next_offset: Option<usize>,
}

#[derive(Default)]
pub(super) struct ProviderCallIds(Mutex<CallIds>);

#[derive(Default)]
struct CallIds {
    regular: BTreeSet<String>,
    urgent: BTreeSet<String>,
}

impl ProviderCallIds {
    fn reserve(&self, id: &str, urgent: bool) -> Result<(), ProviderToolError> {
        let mut ids = self.0.lock().unwrap_or_else(|p| p.into_inner());
        if ids.regular.contains(id) || ids.urgent.contains(id) {
            return Err(ProviderToolError::Duplicate);
        }
        let (lane, limit) = if urgent {
            (&mut ids.urgent, MAX_URGENT_CALLS_PER_RUN)
        } else {
            (&mut ids.regular, MAX_CALLS_PER_RUN)
        };
        if lane.len() == limit {
            return Err(ProviderToolError::Capacity);
        }
        lane.insert(id.into());
        Ok(())
    }
}

fn tool_name(value: &str) -> bool {
    value.len() <= MAX_IDENTIFIER_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

impl Server {
    pub(crate) fn assistant_tool_catalogue(
        &self,
        run: &AssistantRun,
        prefix: &str,
        offset: usize,
    ) -> Result<CataloguePage, ProviderToolError> {
        self.check_provider_run(run)?;
        if !tool_name(prefix) {
            return Err(ProviderToolError::InvalidCatalogueQuery);
        }
        let mut tools: Vec<_> = mcp_tools::catalogue()
            .into_iter()
            .filter(|tool| {
                tool["name"].as_str().is_some_and(|name| {
                    name.starts_with(prefix) && mcp_tools::assistant_tool_denial(name).is_none()
                })
            })
            .collect();
        tools.sort_unstable_by(|left, right| left["name"].as_str().cmp(&right["name"].as_str()));
        if offset > tools.len() {
            return Err(ProviderToolError::InvalidCatalogueQuery);
        }
        let end = (offset + TOOL_PAGE_SIZE).min(tools.len());
        let page = tools[offset..end]
            .iter()
            .map(|tool| CatalogueEntry {
                name: tool["name"].as_str().unwrap_or_default().into(),
                description: tool["description"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(MAX_INDEX_DESCRIPTION_CHARS)
                    .collect(),
                read_only: tool["annotations"]["readOnlyHint"] == true,
            })
            .collect();
        self.check_provider_run(run)?;
        Ok(CataloguePage {
            tools: page,
            next_offset: (end < tools.len()).then_some(end),
        })
    }

    pub(crate) fn assistant_tool_definition(
        &self,
        run: &AssistantRun,
        name: &str,
    ) -> Result<Value, ProviderToolError> {
        self.check_provider_run(run)?;
        if name.is_empty() || !tool_name(name) {
            return Err(ProviderToolError::InvalidCatalogueQuery);
        }
        if mcp_tools::assistant_tool_denial(name).is_some() {
            return Err(ProviderToolError::UnknownTool);
        }
        let definition = mcp_tools::catalogue()
            .into_iter()
            .find(|tool| tool["name"] == name)
            .ok_or(ProviderToolError::UnknownTool)?;
        self.check_provider_run(run)?;
        Ok(definition)
    }

    /// Execute a complete provider tool call. Provider callbacks cannot
    /// recreate a run or submit twice under one provider call identity.
    pub(crate) async fn call_assistant_provider(
        self: &Arc<Self>,
        run: &AssistantRun,
        request: ProviderToolCall,
    ) -> Result<ProviderToolResult, ProviderToolError> {
        self.call_assistant_provider_with_approval(run, request, super::execution::ApprovalPolicy::Native).await
    }

    pub(super) async fn call_assistant_provider_with_approval(
        self: &Arc<Self>,
        run: &AssistantRun,
        request: ProviderToolCall,
        approval: super::execution::ApprovalPolicy,
    ) -> Result<ProviderToolResult, ProviderToolError> {
        self.check_provider_run(run)?;
        if request.call_id.is_empty()
            || request.call_id.len() > MAX_IDENTIFIER_BYTES
            || request.call_id.chars().any(|ch| ch.is_control())
            || request.name.is_empty()
            || !tool_name(&request.name)
        {
            return Err(ProviderToolError::InvalidCall);
        }
        let invocation = Invocation::new(request.name, request.arguments)
            .with_approval(approval);
        run.provider_calls
            .reserve(&request.call_id, invocation.is_urgent())?;
        let result = self.execute_tool(run.clone().into(), invocation).await;
        self.deliver_provider_result(run, request.call_id, result)
    }

    pub(super) fn check_provider_run(&self, run: &AssistantRun) -> Result<(), ProviderToolError> {
        if self.caller_authorized(&Caller::Assistant(run.clone()), false) {
            Ok(())
        } else {
            Err(ProviderToolError::Retired)
        }
    }

    fn deliver_provider_result(
        &self,
        run: &AssistantRun,
        call_id: String,
        result: Value,
    ) -> Result<ProviderToolResult, ProviderToolError> {
        self.check_provider_run(run)?;
        Ok(ProviderToolResult {
            run: run.identity(),
            call_id,
            result,
        })
    }
}

#[cfg(test)]
#[path = "provider_external_parity_tests.rs"]
mod external_parity_tests;
#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
