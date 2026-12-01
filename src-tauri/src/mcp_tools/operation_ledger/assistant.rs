use super::{Operation, State};
use serde::Serialize;
use serde_json::Value;
use std::collections::{BTreeMap, VecDeque};
use uuid::Uuid;

const RETIRED_RUNS: usize = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum OperationPhase {
    Pending,
    AwaitingApproval,
    Executing,
    Completed,
    Failed,
    Rejected,
    Cancelled,
    Stale,
    Expired,
    Uncertain,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OperationReceipt {
    pub(crate) operation_id: Uuid,
    pub(crate) proposal_id: Option<Uuid>,
    pub(crate) phase: OperationPhase,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) profile_id: Option<Uuid>,
}

pub(super) fn saved_profile_id(tool: &str, result: &Value) -> Option<Uuid> {
    if !matches!(
        tool,
        "profile_create" | "profile_duplicate" | "profile_rename" | "profile_import" | "profile_save_prepared"
    ) {
        return None;
    }
    let id = result["data"]["document"]["id"].as_str()?;
    Uuid::parse_str(id).ok().filter(|parsed| parsed.to_string() == id)
}

#[derive(Default)]
pub(super) struct Runs {
    active: Option<Run>,
    retired: VecDeque<Run>,
}

pub(super) struct Run {
    pub(super) key: String,
    pub(super) operations: BTreeMap<String, Operation>,
    pub(super) cancelled: bool,
}

impl Runs {
    pub(super) fn start(&mut self, client: &str) {
        debug_assert!(self.active.is_none());
        self.active = Some(Run {
            key: client.into(),
            operations: BTreeMap::new(),
            cancelled: false,
        });
    }

    pub(super) fn active(&mut self, client: &str) -> Option<&mut Run> {
        self.active.as_mut().filter(|run| run.key == client)
    }

    pub(super) fn take_active(&mut self, client: &str) -> Option<Run> {
        self.active(client)?;
        self.active.take()
    }

    pub(super) fn active_operations(&mut self) -> Option<&mut BTreeMap<String, Operation>> {
        self.active.as_mut().map(|run| &mut run.operations)
    }

    pub(super) fn completion(&mut self, client: &str, id: &str) -> Option<(&mut Operation, bool)> {
        if let Some(run) = self.active.as_mut().filter(|run| run.key == client) {
            run.operations.get_mut(id).map(|entry| (entry, true))
        } else {
            self.retired.iter_mut().find(|run| run.key == client)?
                .operations.get_mut(id).map(|entry| (entry, false))
        }
    }

    pub(super) fn remember(&mut self, mut run: Run) {
        if run.operations.is_empty() {
            return;
        }
        for operation in run.operations.values_mut() {
            if let State::Terminal(_, result) = &mut operation.state {
                *result = serde_json::Value::Null;
            }
        }
        if self.retired.len() == RETIRED_RUNS {
            self.retired.pop_front();
        }
        self.retired.push_back(run);
    }

    pub(super) fn retired(&mut self, client: &str) -> Option<&mut Run> {
        self.retired.iter_mut().find(|run| run.key == client)
    }
}
