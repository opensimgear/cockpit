//! Durable identities and cleanup receipts. Approval authority stays in memory.
use super::cleanup_checkpoint::{Checkpoint, TargetOutcome};
use osg_persistence::{Database, Repository};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, path::Path};

const MAX_CREDENTIAL_RECORDS: usize = 4096;
const MAX_ASSISTANT_RECORDS: usize = 512;
const MAX_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Phase {
    Awaiting,
    Executing,
    Completed,
    Failed,
    Rejected,
    Cancelled,
    Stale,
    Expired,
    Uncertain,
}

impl Phase {
    fn permits(self, next: Self) -> bool {
        self == next || match self {
            Self::Awaiting => matches!(next,
                Self::Executing | Self::Failed | Self::Rejected | Self::Cancelled | Self::Stale | Self::Expired),
            Self::Executing => !matches!(next, Self::Awaiting | Self::Executing),
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Record {
    pub(super) client: String,
    pub(super) operation: String,
    pub(super) signature: String,
    pub(super) proposal: String,
    pub(super) phase: Phase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) cleanup: Option<Checkpoint>,
}

pub(super) enum CleanupChange {
    Begin(usize),
    Settle(usize, TargetOutcome),
}

pub(super) struct Journal {
    repository: Repository<Vec<Record>>,
    records: Vec<Record>,
}

impl Journal {
    pub(super) fn open(anchor: &Path, live_clients: &[String]) -> Result<Self, String> {
        if live_clients.len() > 256 || live_clients.iter().any(|client| !credential_client(client)) {
            return Err("Invalid MCP journal credential inventory.".into());
        }
        let repository = Repository::new(
            Database::for_namespace(anchor)?, "security", "mcp-approval-journal", MAX_BYTES, validate,
        )?;
        let mut records = repository.load()?.unwrap_or_default();
        let previous = records.len();
        records.retain(|record| live_clients.contains(&record.client));
        if records.len() != previous {
            repository.save(&records)?;
        }
        Ok(Self { repository, records })
    }

    pub(super) fn records(&self) -> &[Record] {
        &self.records
    }

    pub(super) fn insert(&mut self, record: Record) -> Result<(), String> {
        validate_record(&record)?;
        if let Some(existing) = self.records.iter().find(|existing| {
            existing.client == record.client && existing.operation == record.operation
        }) {
            return if existing == &record { Ok(()) }
                else { Err("MCP journal operation identity conflict.".into()) };
        }
        if record.phase != Phase::Awaiting {
            return Err("A new MCP journal operation must await approval.".into());
        }
        let mut next = self.records.clone();
        let assistant = super::operation_ledger::assistant_client(&record.client);
        let (credentials, runs) = record_counts(&next);
        if assistant && runs == MAX_ASSISTANT_RECORDS {
            let oldest = next.iter().position(|existing| {
                super::operation_ledger::assistant_client(&existing.client) && existing.client != record.client
            }).ok_or("The assistant journal has reached its current run capacity.")?;
            next.remove(oldest);
        } else if !assistant && credentials == MAX_CREDENTIAL_RECORDS {
            return Err("MCP approval journal is full. Retire an unused credential before admitting more protected work.".into());
        }
        next.push(record);
        self.repository.save(&next)?;
        self.records = next;
        Ok(())
    }

    pub(super) fn advance(
        &mut self,
        client: &str,
        operation: &str,
        proposal: &str,
        phase: Phase,
    ) -> Result<(), String> {
        self.finish(client, operation, proposal, phase, None)
    }

    pub(super) fn finish(
        &mut self, client: &str, operation: &str, proposal: &str,
        phase: Phase, cancellation_requested: Option<bool>,
    ) -> Result<(), String> {
        let index = self.index(client, operation, proposal)?;
        let current = self.records[index].phase;
        if !current.permits(phase) {
            return Err("Invalid MCP journal phase transition.".into());
        }
        if current == phase && cancellation_requested.is_none() {
            return Ok(());
        }
        let mut next = self.records.clone();
        next[index].phase = phase;
        if let (Some(cleanup), Some(cancelled)) = (&mut next[index].cleanup, cancellation_requested) {
            cleanup.finish(cancelled);
        }
        self.repository.save(&next)?;
        self.records = next;
        Ok(())
    }

    pub(super) fn checkpoint_cleanup(
        &mut self, client: &str, operation: &str, proposal: &str, change: CleanupChange,
    ) -> Result<(), String> {
        let index = self.index(client, operation, proposal)?;
        if self.records[index].phase != Phase::Executing {
            return Err("The cleanup is no longer executing.".into());
        }
        let mut next = self.records.clone();
        let cleanup = next[index].cleanup.as_mut().ok_or("Cleanup checkpoint is unavailable.")?;
        match change {
            CleanupChange::Begin(index) => cleanup.begin(index)?,
            CleanupChange::Settle(index, outcome) => cleanup.settle(index, outcome)?,
        }
        self.repository.save(&next)?;
        self.records = next;
        Ok(())
    }

    fn index(&self, client: &str, operation: &str, proposal: &str) -> Result<usize, String> {
        self.records.iter().position(|record| {
            record.client == client && record.operation == operation && record.proposal == proposal
        }).ok_or_else(|| "MCP journal operation identity is unknown.".into())
    }
}

fn canonical_uuid(value: &str) -> bool {
    uuid::Uuid::parse_str(value).is_ok_and(|id| id.to_string() == value)
}

fn valid_client(value: &str) -> bool {
    credential_client(value)
        || value.strip_prefix(super::ASSISTANT_RUN_PREFIX).is_some_and(canonical_uuid)
}

fn credential_client(value: &str) -> bool {
    value.strip_prefix("mcp-").is_some_and(canonical_uuid)
}

fn validate_record(record: &Record) -> Result<(), String> {
    if !valid_client(&record.client) || !canonical_uuid(&record.operation)
        || !canonical_uuid(&record.proposal) || record.signature.len() != 64
        || !record.signature.bytes().all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err("Invalid MCP approval journal identity.".into());
    }
    if let Some(cleanup) = &record.cleanup {
        cleanup.validate()?;
    }
    Ok(())
}

fn validate(records: &Vec<Record>) -> Result<(), String> {
    let (credentials, runs) = record_counts(records);
    if credentials > MAX_CREDENTIAL_RECORDS || runs > MAX_ASSISTANT_RECORDS {
        return Err("Oversized MCP approval journal.".into());
    }
    let mut operations = BTreeSet::new();
    let mut proposals = BTreeSet::new();
    for record in records {
        validate_record(record)?;
        if !operations.insert((&record.client, &record.operation)) || !proposals.insert(&record.proposal) {
            return Err("Duplicate MCP approval journal identity.".into());
        }
    }
    Ok(())
}

fn record_counts(records: &[Record]) -> (usize, usize) {
    let runs = records.iter().filter(|record| {
        super::operation_ledger::assistant_client(&record.client)
    }).count();
    (records.len() - runs, runs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(client: &str) -> Record {
        Record {
            client: client.into(),
            operation: uuid::Uuid::new_v4().to_string(),
            signature: "a".repeat(64),
            proposal: uuid::Uuid::new_v4().to_string(),
            phase: Phase::Awaiting,
            cleanup: None,
        }
    }

    fn client() -> String {
        format!("mcp-{}", uuid::Uuid::new_v4())
    }

    #[test]
    fn new_assistant_approval_prunes_only_an_older_assistant_record() {
        let root = crate::test_directory();
        let anchor = root.path().join("mcp.json");
        let external = client();
        let assistant = |id| format!("{}{}", super::super::ASSISTANT_RUN_PREFIX, uuid::Uuid::from_u128(id));
        let mut journal = Journal::open(&anchor, &[external.clone()]).unwrap();
        let credential_record = record(&external);
        journal.records.push(credential_record.clone());
        let first = record(&assistant(1));
        journal.records.push(first.clone());
        journal.records.extend((2..=MAX_ASSISTANT_RECORDS as u128).map(|id| record(&assistant(id))));

        let next = record(&assistant(1000));
        journal.insert(next.clone()).unwrap();
        assert_eq!(record_counts(journal.records()), (1, MAX_ASSISTANT_RECORDS));
        assert!(!journal.records().contains(&first));
        assert!(journal.records().contains(&next));
        assert_eq!(journal.records().first().unwrap(), &credential_record);
        drop(journal);
        assert_eq!(Journal::open(&anchor, &[external]).unwrap().records(), &[credential_record]);
    }

    #[test]
    fn phase_and_identity_survive_reopen_without_approval_authority() {
        let root = crate::test_directory();
        let anchor = root.path().join("mcp.json");
        let client = client();
        let clients = vec![client.clone()];
        let mut journal = Journal::open(&anchor, &clients).unwrap();
        let mut pending = record(&client);
        journal.insert(pending.clone()).unwrap();
        journal.insert(pending.clone()).unwrap();
        journal.advance(&client, &pending.operation, &pending.proposal, Phase::Executing).unwrap();
        pending.phase = Phase::Executing;
        drop(journal);
        let mut reopened = Journal::open(&anchor, &clients).unwrap();
        assert_eq!(reopened.records(), &[pending.clone()]);
        reopened.advance(&client, &pending.operation, &pending.proposal, Phase::Uncertain).unwrap();
        assert!(reopened.advance(&client, &pending.operation, &pending.proposal, Phase::Executing).is_err());
        assert_eq!(reopened.records()[0].phase, Phase::Uncertain);
    }

    #[test]
    fn live_credentials_retain_records_and_retired_credentials_are_pruned() {
        let root = crate::test_directory();
        let anchor = root.path().join("mcp.json");
        let live = client();
        let retired = client();
        let mut journal = Journal::open(&anchor, &[live.clone(), retired.clone()]).unwrap();
        let retained = record(&live);
        journal.insert(retained.clone()).unwrap();
        journal.insert(record(&retired)).unwrap();
        drop(journal);
        let reopened = Journal::open(&anchor, &[live]).unwrap();
        assert_eq!(reopened.records(), &[retained]);
    }

    #[test]
    fn invalid_identities_and_unapproved_completion_cannot_be_saved() {
        let root = crate::test_directory();
        let anchor = root.path().join("mcp.json");
        let client = client();
        let mut journal = Journal::open(&anchor, &[client.clone()]).unwrap();
        let pending = record(&client);
        let mut invalid = pending.clone();
        invalid.signature = "osg_mcp_secret".into();
        assert!(journal.insert(invalid).is_err());
        journal.insert(pending.clone()).unwrap();
        assert!(journal.advance(&client, &pending.operation, &pending.proposal, Phase::Completed).is_err());
        assert!(journal.advance(&client, &pending.operation, &uuid::Uuid::new_v4().to_string(), Phase::Executing).is_err());
        let mut altered = pending.clone();
        altered.signature = "b".repeat(64);
        assert!(journal.insert(altered).is_err());
        assert_eq!(journal.records(), &[pending]);
    }

    #[test]
    fn concurrent_journal_writer_fails_without_advancing_its_cache() {
        let root = crate::test_directory();
        let anchor = root.path().join("mcp.json");
        let client = client();
        let clients = vec![client.clone()];
        let mut first = Journal::open(&anchor, &clients).unwrap();
        let mut stale = Journal::open(&anchor, &clients).unwrap();
        let committed = record(&client);
        first.insert(committed.clone()).unwrap();
        assert!(stale.insert(record(&client)).is_err());
        assert!(stale.records().is_empty());
        assert_eq!(Journal::open(&anchor, &clients).unwrap().records(), &[committed]);
    }
}
