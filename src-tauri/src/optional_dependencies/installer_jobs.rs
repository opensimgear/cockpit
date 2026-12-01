//! Durable, idempotent receipts for optional dependency installer jobs.
use osg_persistence::{Change, Database};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{path::Path, sync::Mutex};

#[path = "installer_jobs/platform.rs"]
mod platform;
use platform::{boot_identity, process_identity};

const DOMAIN: &str = "recovery-optional-dependencies";
const KEY: &str = "installer-jobs";
const MAX_JOBS: usize = 128;
const MAX_DOCUMENT_BYTES: usize = 4 * 1024 * 1024;
const MAX_PACKAGE_BYTES: usize = 16 * 1024;
const CAS_ATTEMPTS: usize = 16;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum JobPhase {
    Preflight,
    AwaitingConsent,
    Installing,
    Completed,
    Cancelled,
    Failed,
    RestartRequired,
    Uncertain,
}

impl JobPhase {
    fn terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Cancelled | Self::Failed | Self::RestartRequired
        )
    }

    fn may_advance_to(self, next: Self) -> bool {
        use JobPhase::*;
        matches!(
            (self, next),
            (Preflight, AwaitingConsent | Failed | Cancelled)
                | (AwaitingConsent, Installing | Cancelled | Failed | Uncertain)
                | (
                    Installing,
                    Completed | Cancelled | Failed | RestartRequired | Uncertain
                )
        ) || self == next
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct Job {
    id: String,
    package: Value,
    phase: JobPhase,
    exit_code: Option<i32>,
    message: String,
    client: Option<String>,
    operation_id: Option<String>,
    signature: Option<String>,
    block_boot: Option<String>,
    owner_pid: Option<u32>,
    owner_process: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
struct Ledger {
    jobs: Vec<Job>,
}

pub(crate) struct InstallerJobs {
    database: Database,
    gate: Mutex<()>,
    boot: String,
}

impl InstallerJobs {
    pub(crate) fn open(anchor: &Path) -> Result<Self, String> {
        Self::open_with_boot(anchor, boot_identity())
    }

    fn open_with_boot(anchor: &Path, boot: String) -> Result<Self, String> {
        let store = Self {
            database: Database::for_namespace(anchor)?,
            gate: Mutex::new(()),
            boot,
        };
        store.mutate(|ledger| {
            for job in &mut ledger.jobs {
                if job.block_boot.as_deref() == Some(&store.boot)
                    && job.owner_pid.zip(job.owner_process.as_ref()).is_some_and(
                        |(pid, expected)| process_identity(pid).as_ref() == Some(expected),
                    )
                {
                    continue;
                }
                match job.phase {
                    JobPhase::Preflight => {
                        job.phase = JobPhase::Failed;
                        job.message = "Installer job was interrupted before Windows consent.".into();
                        job.block_boot = None;
                        job.owner_pid = None;
                        job.owner_process = None;
                    }
                    JobPhase::AwaitingConsent | JobPhase::Installing => {
                        job.phase = JobPhase::Uncertain;
                        job.message = "Installer launch was interrupted; inspect the dependency before retrying.".into();
                        job.owner_pid = None;
                        job.owner_process = None;
                        // Keep the reservation tied to its original boot. A reboot
                        // releases the blocker without rewriting its receipt.
                    }
                    _ => {}
                }
            }
            Ok(())
        })?;
        Ok(store)
    }

    pub(crate) fn reserve(
        &self,
        job_id: &str,
        identity: Option<(&str, &str, &str)>,
        package: &Value,
    ) -> Result<(Value, bool), String> {
        validate_id(job_id)?;
        if serde_json::to_vec(package)
            .map_err(|_| "Installer package cannot be encoded.")?
            .len()
            > MAX_PACKAGE_BYTES
        {
            return Err("Installer package exceeds its receipt limit.".into());
        }
        if let Some((client, operation_id, signature)) = identity {
            validate_id(client)?;
            validate_id(operation_id)?;
            validate_id(signature)?;
        }
        let identity = identity.map(|(client, operation_id, signature)| {
            (
                client.to_owned(),
                operation_id.to_owned(),
                signature.to_owned(),
            )
        });
        let _guard = self
            .gate
            .lock()
            .map_err(|_| "Installer job store is unavailable.")?;
        self.mutate_locked(|ledger| {
            if let Some(existing) = ledger.jobs.iter().find(|job| job.id == job_id) {
                if same_reservation(existing, identity.as_ref(), package) {
                    return Ok((receipt(existing), false));
                }
                return Err("Installer job id is already reserved for another request.".into());
            }
            if let Some((client, operation_id, signature)) = identity.as_ref() {
                if let Some(existing) = ledger.jobs.iter().find(|job| {
                    job.client.as_deref() == Some(client)
                        && job.operation_id.as_deref() == Some(operation_id)
                }) {
                    if existing.signature.as_deref() == Some(signature) {
                        return Ok((receipt(existing), false));
                    }
                    return Err("Installer operation id is already reserved with different contents.".into());
                }
            }
            if has_blocking_job(ledger, &self.boot) {
                return Err("Another dependency installer is already running or needs review before retrying.".into());
            }
            if ledger.jobs.len() >= MAX_JOBS {
                return Err("Installer receipt history is full; preserve existing receipts before starting another setup.".into());
            }
            let job = Job {
                id: job_id.into(),
                package: package.clone(),
                phase: JobPhase::Preflight,
                exit_code: None,
                message: "Installer request reserved; validating the pinned package.".into(),
                client: identity.as_ref().map(|value| value.0.clone()),
                operation_id: identity.as_ref().map(|value| value.1.clone()),
                signature: identity.as_ref().map(|value| value.2.clone()),
                block_boot: Some(self.boot.clone()),
                owner_pid: Some(std::process::id()),
                owner_process: process_identity(std::process::id()),
            };
            let result = receipt(&job);
            ledger.jobs.push(job);
            Ok((result, true))
        })
    }

    pub(crate) fn advance(
        &self,
        job_id: &str,
        phase: JobPhase,
        exit_code: Option<i32>,
        message: &str,
    ) -> Result<Value, String> {
        validate_id(job_id)?;
        if message.len() > 4096 {
            return Err("Installer receipt message exceeds its limit.".into());
        }
        let _guard = self
            .gate
            .lock()
            .map_err(|_| "Installer job store is unavailable.")?;
        self.mutate_locked(|ledger| {
            let job = ledger
                .jobs
                .iter_mut()
                .find(|job| job.id == job_id)
                .ok_or_else(|| "Installer job was not reserved.".to_owned())?;
            if !job.phase.may_advance_to(phase) {
                return Err("Installer job phase transition is not allowed.".into());
            }
            job.phase = phase;
            job.exit_code = exit_code;
            job.message = message.into();
            if phase == JobPhase::Uncertain {
                job.block_boot = Some(self.boot.clone());
            } else if phase.terminal() {
                job.block_boot = None;
            }
            if !matches!(
                phase,
                JobPhase::Preflight | JobPhase::AwaitingConsent | JobPhase::Installing
            ) {
                job.owner_pid = None;
                job.owner_process = None;
            }
            Ok(receipt(job))
        })
    }

    pub(crate) fn read(&self, job_id: &str) -> Result<Value, String> {
        validate_id(job_id)?;
        let _guard = self
            .gate
            .lock()
            .map_err(|_| "Installer job store is unavailable.")?;
        let ledger = self.read_ledger()?;
        ledger
            .jobs
            .iter()
            .find(|job| job.id == job_id)
            .map(receipt)
            .ok_or_else(|| "Installer job was not found.".into())
    }

    pub(crate) fn replay(
        &self,
        client: &str,
        operation_id: &str,
        signature: &str,
    ) -> Result<Option<Value>, String> {
        validate_id(client)?;
        validate_id(operation_id)?;
        validate_id(signature)?;
        let _guard = self
            .gate
            .lock()
            .map_err(|_| "Installer job store is unavailable.")?;
        let ledger = self.read_ledger()?;
        match ledger.jobs.iter().find(|job| {
            job.client.as_deref() == Some(client)
                && job.operation_id.as_deref() == Some(operation_id)
        }) {
            Some(job) if job.signature.as_deref() == Some(signature) => Ok(Some(receipt(job))),
            Some(_) => {
                Err("Installer operation id is already reserved with different contents.".into())
            }
            None => Ok(None),
        }
    }

    pub(crate) fn busy(&self) -> bool {
        let Ok(_guard) = self.gate.lock() else {
            return true;
        };
        let Ok(ledger) = self.read_ledger() else {
            return true;
        };
        has_blocking_job(&ledger, &self.boot)
    }

    fn mutate<T>(&self, edit: impl FnMut(&mut Ledger) -> Result<T, String>) -> Result<T, String> {
        let _guard = self
            .gate
            .lock()
            .map_err(|_| "Installer job store is unavailable.")?;
        self.mutate_locked(edit)
    }

    fn mutate_locked<T>(
        &self,
        mut edit: impl FnMut(&mut Ledger) -> Result<T, String>,
    ) -> Result<T, String> {
        for _ in 0..CAS_ATTEMPTS {
            let (revision, record) = self.database.read_with_revision(DOMAIN, KEY)?;
            let mut ledger = match record {
                Some(record) => {
                    if record.payload.len() > MAX_DOCUMENT_BYTES {
                        return Err("Installer receipt history exceeds its storage limit.".into());
                    }
                    serde_json::from_slice::<Ledger>(&record.payload).map_err(|_| {
                        "Installer receipt history is invalid; preserve the database."
                    })?
                }
                None => Ledger::default(),
            };
            validate_ledger(&ledger)?;
            let output = edit(&mut ledger)?;
            let payload = serde_json::to_vec(&ledger)
                .map_err(|_| "Installer receipt history cannot be encoded.")?;
            if payload.len() > MAX_DOCUMENT_BYTES {
                return Err("Installer receipt history exceeds its storage limit.".into());
            }
            match self.database.commit(&[Change {
                domain: DOMAIN,
                key: KEY,
                expected_revision: revision,
                payload: Some(&payload),
            }]) {
                Ok(_) => return Ok(output),
                Err(error) if error.contains("revision conflict") => continue,
                Err(error) => return Err(error),
            }
        }
        Err("Installer job store changed repeatedly; retry the request.".into())
    }

    fn read_ledger(&self) -> Result<Ledger, String> {
        let Some(record) = self.database.read(DOMAIN, KEY)? else {
            return Ok(Ledger::default());
        };
        if record.payload.len() > MAX_DOCUMENT_BYTES {
            return Err("Installer receipt history exceeds its storage limit.".into());
        }
        let ledger: Ledger = serde_json::from_slice(&record.payload)
            .map_err(|_| "Installer receipt history is invalid; preserve the database.")?;
        validate_ledger(&ledger)?;
        Ok(ledger)
    }
}

fn validate_id(value: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        Err("Invalid installer job identity.".into())
    } else {
        Ok(())
    }
}

fn validate_ledger(ledger: &Ledger) -> Result<(), String> {
    if ledger.jobs.len() > MAX_JOBS {
        return Err("Installer receipt history exceeds its record limit.".into());
    }
    for (index, job) in ledger.jobs.iter().enumerate() {
        validate_id(&job.id)?;
        if ledger.jobs[..index].iter().any(|prior| {
            prior.id == job.id
                || (job.client.is_some()
                    && prior.client == job.client
                    && prior.operation_id == job.operation_id)
        }) {
            return Err("Installer receipt history contains duplicate identities.".into());
        }
    }
    Ok(())
}

fn same_reservation(
    job: &Job,
    identity: Option<&(String, String, String)>,
    package: &Value,
) -> bool {
    job.package == *package
        && match (
            identity,
            job.client.as_deref(),
            job.operation_id.as_deref(),
            job.signature.as_deref(),
        ) {
            (None, None, None, None) => true,
            (
                Some((client, operation, signature)),
                Some(saved_client),
                Some(saved_operation),
                Some(saved_signature),
            ) => {
                client == saved_client
                    && operation == saved_operation
                    && signature == saved_signature
            }
            _ => false,
        }
}

fn receipt(job: &Job) -> Value {
    json!({
        "jobId": job.id,
        "package": job.package,
        "phase": job.phase,
        "exitCode": job.exit_code,
        "message": job.message,
    })
}

fn has_blocking_job(ledger: &Ledger, boot: &str) -> bool {
    ledger.jobs.iter().any(|job| {
        matches!(
            job.phase,
            JobPhase::Preflight | JobPhase::AwaitingConsent | JobPhase::Installing
        ) || (job.phase == JobPhase::Uncertain && job.block_boot.as_deref() == Some(boot))
    })
}

#[cfg(test)]
#[path = "installer_jobs/tests.rs"]
mod tests;
