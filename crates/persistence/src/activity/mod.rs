//! Durable activity history, separate from operational records and credentials.
use crate::{failure, Database};
use rusqlite::{params, Connection, TransactionBehavior};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

mod query;

const DAY_MS: i64 = 86_400_000;
const MAX_DATE: i64 = 253_402_300_799_999;

pub(crate) fn initialize(connection: &mut Connection, expected_epoch: &str) -> Result<(), String> {
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(failure)?;
    if crate::epoch::read(&tx)? != expected_epoch {
        return Err(
            "The database was restored or replaced. Restart Cockpit before continuing.".into(),
        );
    }
    tx.execute_batch(include_str!("schema.sql"))
        .map_err(failure)?;
    tx.commit().map_err(failure)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityEvent {
    pub id: u64,
    pub occurred_at: i64,
    pub category: String,
    pub event_type: String,
    pub level: String,
    pub message: String,
    pub detail: String,
    pub entity_id: Option<String>,
    pub entity_name: Option<String>,
    pub source: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewActivityEvent {
    /// Stable caller-supplied identity used to make retries idempotent.
    pub event_key: String,
    pub occurred_at: i64,
    pub category: String,
    pub event_type: String,
    pub level: String,
    pub message: String,
    pub detail: String,
    pub entity_id: Option<String>,
    pub entity_name: Option<String>,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActivityQuery {
    pub search: String,
    pub categories: Vec<String>,
    pub levels: Vec<String>,
    pub event_types: Vec<String>,
    pub entity_id: Option<String>,
    pub since: Option<i64>,
    pub until: Option<i64>,
    /// Highest event ID admitted by this browsing session. None starts live.
    pub through_id: Option<u64>,
    pub offset: usize,
    pub limit: usize,
}
impl Default for ActivityQuery {
    fn default() -> Self {
        Self {
            search: String::new(),
            categories: vec![],
            levels: vec![],
            event_types: vec![],
            entity_id: None,
            since: None,
            until: None,
            through_id: None,
            offset: 0,
            limit: 100,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActivityPage {
    pub events: Vec<ActivityEvent>,
    pub through_id: u64,
    pub total: usize,
    pub categories: Vec<String>,
    pub levels: Vec<String>,
    pub event_types: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ActivitySettings {
    pub retention_days: u32,
}
impl Default for ActivitySettings {
    fn default() -> Self {
        Self { retention_days: 7 }
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(MAX_DATE as u128) as i64
}
fn valid_date(value: i64) -> bool {
    (0..=MAX_DATE).contains(&value)
}
fn settings(connection: &Connection) -> Result<ActivitySettings, String> {
    connection
        .query_row(
            "SELECT retention_days FROM activity_settings WHERE singleton=1",
            [],
            |row| {
                Ok(ActivitySettings {
                    retention_days: row.get(0)?,
                })
            },
        )
        .map_err(failure)
}
fn prune(connection: &Connection) -> Result<usize, String> {
    let cutoff = now().saturating_sub(i64::from(settings(connection)?.retention_days) * DAY_MS);
    connection.execute("DELETE FROM activity_fts WHERE rowid IN (SELECT id FROM activity_events WHERE occurred_at<?1)", [cutoff]).map_err(failure)?;
    connection.execute("DELETE FROM activity_identity WHERE event_id IN (SELECT id FROM activity_events WHERE occurred_at<?1)", [cutoff]).map_err(failure)?;
    connection
        .execute("DELETE FROM activity_events WHERE occurred_at<?1", [cutoff])
        .map_err(failure)
}
fn validate_event(event: &NewActivityEvent) -> Result<(), String> {
    let fields = [
        &event.category,
        &event.event_type,
        &event.level,
        &event.source,
    ];
    if event.event_key.is_empty()
        || event.event_key.len() > 128
        || !event.event_key.is_ascii()
        || !event
            .event_key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:".contains(&byte))
        || !valid_date(event.occurred_at)
        || fields
            .iter()
            .any(|s| s.trim().is_empty() || s.len() > 4096 || s.chars().any(char::is_control))
        || event.message.trim().is_empty()
        || event.message.len() > 65536
        || event.detail.len() > 1_048_576
        || [event.entity_id.as_ref(), event.entity_name.as_ref()]
            .into_iter()
            .flatten()
            .any(|s| s.len() > 4096)
    {
        return Err("Invalid activity event.".into());
    }
    Ok(())
}

impl Database {
    pub fn activity_append(&self, events: &[NewActivityEvent]) -> Result<(), String> {
        if events.len() > 1024 {
            return Err("Invalid activity batch size.".into());
        }
        for event in events {
            validate_event(event)?;
        }
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failure)?;
        self.verify_epoch(&tx)?;
        for event in events {
            let exists: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM activity_identity WHERE event_key=?1)",
                    [&event.event_key],
                    |row| row.get(0),
                )
                .map_err(failure)?;
            if exists {
                let same_payload: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM activity_identity i JOIN activity_events e ON e.id=i.event_id WHERE i.event_key=?1 AND e.occurred_at=?2 AND e.category=?3 AND e.event_type=?4 AND e.level=?5 AND e.message=?6 AND e.detail=?7 AND e.entity_id IS ?8 AND e.entity_name IS ?9 AND e.source=?10)",
                    params![event.event_key,event.occurred_at,event.category,event.event_type,event.level,event.message,event.detail,event.entity_id,event.entity_name,event.source],
                    |row| row.get(0),
                ).map_err(failure)?;
                if !same_payload {
                    return Err("Activity event key was reused with different content.".into());
                }
                continue;
            }
            tx.execute("INSERT INTO activity_events(occurred_at,category,event_type,level,message,detail,entity_id,entity_name,source) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![event.occurred_at,event.category,event.event_type,event.level,event.message,event.detail,event.entity_id,event.entity_name,event.source]).map_err(failure)?;
            let event_id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO activity_identity(event_key,event_id) VALUES(?1,?2)",
                params![event.event_key, event_id],
            )
            .map_err(failure)?;
            tx.execute("INSERT INTO activity_fts(rowid,message,detail,entity_name,entity_id,event_type,category) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![event_id,event.message,event.detail,event.entity_name,event.entity_id,event.event_type,event.category]).map_err(failure)?;
        }
        prune(&tx)?;
        tx.commit().map_err(failure)
    }
    /// Call periodically from the native storage worker, even while history is closed.
    pub fn activity_prune(&self) -> Result<usize, String> {
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failure)?;
        self.verify_epoch(&tx)?;
        let deleted = prune(&tx)?;
        tx.commit().map_err(failure)?;
        Ok(deleted)
    }
    pub fn activity_clear(&self) -> Result<usize, String> {
        self.activity_clear_through(i64::MAX as u64, || Ok(()))
    }
    pub fn activity_clear_snapshot(&self) -> Result<(u64, u64), String> {
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(failure)?;
        self.verify_epoch(&tx)?;
        tx.query_row("SELECT coalesce(max(id),0), count(*) FROM activity_events", [], |row| {
            Ok((row.get::<_, i64>(0)? as u64, row.get::<_, i64>(1)? as u64))
        }).map_err(failure)
    }
    pub fn activity_clear_through(
        &self,
        through: u64,
        admit: impl FnOnce() -> Result<(), String>,
    ) -> Result<usize, String> {
        let through = i64::try_from(through).map_err(|_| "Invalid activity event boundary.")?;
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failure)?;
        self.verify_epoch(&tx)?;
        admit()?;
        tx.execute("DELETE FROM activity_fts WHERE rowid<=?1", [through])
            .map_err(failure)?;
        tx.execute("DELETE FROM activity_identity WHERE event_id<=?1", [through])
            .map_err(failure)?;
        let deleted = tx
            .execute("DELETE FROM activity_events WHERE id<=?1", [through])
            .map_err(failure)?;
        tx.commit().map_err(failure)?;
        Ok(deleted)
    }
    pub fn activity_settings(&self) -> Result<ActivitySettings, String> {
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(failure)?;
        self.verify_epoch(&tx)?;
        settings(&tx)
    }
    pub fn activity_settings_save(&self, retention_days: u32) -> Result<ActivitySettings, String> {
        self.activity_settings_save_checked(retention_days, None, false, || Ok(()))
    }
    pub fn activity_retention_snapshot(&self) -> Result<(u64, u32), String> {
        let mut connection = self.connection()?;
        let tx = connection.transaction().map_err(failure)?;
        self.verify_epoch(&tx)?;
        retention_snapshot(&tx)
    }
    pub fn activity_settings_save_checked(
        &self,
        retention_days: u32,
        expected_revision: Option<u64>,
        require_approval: bool,
        admit: impl Fn() -> Result<(), String>,
    ) -> Result<ActivitySettings, String> {
        if !(1..=3650).contains(&retention_days) {
            return Err("Activity retention must be between 1 and 3650 days.".into());
        }
        let mut connection = self.connection()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(failure)?;
        self.verify_epoch(&tx)?;
        let (revision, current_days) = retention_snapshot(&tx)?;
        if expected_revision.is_some_and(|expected| expected != revision) {
            return Err("Activity retention revision changed. Request a new approval.".into());
        }
        if require_approval && retention_days < current_days && expected_revision.is_none() {
            return Err("Shortening MCP Activity retention requires desktop approval.".into());
        }
        admit()?;
        tx.execute(
            "UPDATE activity_settings SET retention_days=?1 WHERE singleton=1",
            [retention_days],
        )
        .map_err(failure)?;
        prune(&tx)?;
        // SQLite writer admission can wait. Recheck the original authority
        // after statements have run and roll them back if it has expired.
        admit()?;
        tx.commit().map_err(failure)?;
        Ok(ActivitySettings { retention_days })
    }
}

fn retention_snapshot(connection: &Connection) -> Result<(u64, u32), String> {
    connection.query_row(
        "SELECT revision,retention_days FROM activity_retention_revision CROSS JOIN activity_settings WHERE activity_retention_revision.singleton=1 AND activity_settings.singleton=1",
        [],
        |row| Ok((row.get::<_, i64>(0)? as u64, row.get(1)?)),
    ).map_err(failure)
}

#[cfg(test)]
mod retention_tests;

#[cfg(test)]
mod concurrency_tests;
#[cfg(test)]
mod idempotency_tests;
#[cfg(test)]
mod query_tests;
#[cfg(test)]
mod tests;
