//! The mutable backup catalogue and restart intent live in SQLite. Completed
//! bundles are immutable user exports; no loose file is a settings authority.
use osg_persistence::{Change, Database, NamespaceLease};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
mod create_operation;
mod model;
mod observation;
use model::*;
mod assets;
mod startup;
mod trust;
pub(crate) use startup::{bind_restart, initialize, release_namespace};
#[cfg(test)]
mod tests;
const INDEX_LIMIT: usize = 64 * 1024;
const MANIFEST_LIMIT: u64 = 512 * 1024;
pub(crate) struct Runtime {
    database: Result<Database, String>,
    root: PathBuf,
    controls: Mutex<ControlState>,
    creating: Mutex<Option<create_operation::CreateOperation>>,
    observation: Mutex<Option<observation::Observation>>,
}

#[derive(Default)]
struct ControlState {
    restart_scheduled: bool,
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct RestartApproval {
    pub(crate) backup_id: String,
    pub(crate) revision: u64,
    epoch: String,
}

impl Runtime {
    #[cfg(test)]
    pub(crate) fn fixture(database: Database, root: PathBuf) -> Self {
        Self {
            database: Ok(database),
            root,
            controls: Mutex::default(),
            creating: Mutex::new(None),
            observation: Mutex::new(None),
        }
    }
    pub fn new(native: bool) -> Self {
        let anchor = crate::config_paths::config_path();
        Self {
            database: if native {
                Database::for_namespace(&anchor)
            } else {
                Err("Backups require the native Cockpit.".into())
            },
            root: anchor.parent().unwrap_or(Path::new("")).to_owned(),
            controls: Mutex::default(),
            creating: Mutex::new(None),
            observation: Mutex::new(None),
        }
    }
    fn database(&self) -> Result<&Database, String> {
        self.database.as_ref().map_err(Clone::clone)
    }
    pub(crate) fn epoch(&self) -> Result<&str, String> {
        Ok(self.database()?.epoch())
    }
    fn index(&self) -> Result<(u64, Index), String> {
        let (revision, record) = self.database()?.read_with_revision("storage", "backups")?;
        let index = if let Some(record) = record {
            if record.payload.len() > INDEX_LIMIT {
                return Err("Backup inventory exceeds its byte budget.".into());
            }
            serde_json::from_slice(&record.payload)
                .map_err(|_| "Invalid backup inventory. Preserve the database.")?
        } else {
            Index::default()
        };
        index.validate()?;
        Ok((revision, index))
    }
    fn pending(&self) -> Result<Option<Pending>, String> {
        self.pending_with_revision().map(|(_, pending)| pending)
    }
    fn pending_with_revision(&self) -> Result<(u64, Option<Pending>), String> {
        let (revision, record) = self.database()?.read_with_revision("storage", "pending-restore")?;
        let pending = record
            .map(|r| -> Result<Pending, String> {
                if r.payload.len() > 4096 {
                    return Err("Invalid pending restore.".into());
                }
                let value: Pending =
                    serde_json::from_slice(&r.payload).map_err(|_| "Invalid pending restore.")?;
                value.validate()?;
                Ok(value)
            })
            .transpose()?;
        Ok((revision, pending))
    }
    fn directory(&self, id: &str) -> Result<PathBuf, String> {
        if !model::id(id) {
            return Err("Choose a saved backup identity.".into());
        }
        let directory = self.root.join("backups").join(id);
        osg_persistence::check_path(&directory.join("manifest.json"), false)?;
        Ok(directory)
    }
    pub fn restart(&self) -> Result<Value, String> {
        self.restart_admitted(None, || Ok(()))
    }
    pub(crate) fn restart_preview(&self) -> Result<RestartApproval, String> {
        self.restart_target()?.ok_or_else(|| "Queue a restore before restarting through storage controls.".into())
    }
    fn restart_target(&self) -> Result<Option<RestartApproval>, String> {
        let (revision, pending) = self.pending_with_revision()?;
        let epoch = self.epoch()?;
        Ok(pending.map(|pending| RestartApproval {
            backup_id: pending.id,
            revision,
            epoch: epoch.into(),
        }))
    }
    pub(crate) fn restart_admitted<G>(
        &self,
        expected: Option<&RestartApproval>,
        admit: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let mut controls = self.controls.lock().map_err(|_| "Backup controls are unavailable.")?;
        let actual = self.restart_target()?;
        if expected.is_some_and(|expected| actual.as_ref() != Some(expected)) {
            return Err("Queued restore revision conflict. Request a new approval.".into());
        }
        if actual.is_none() {
            return Err("Queue a restore before restarting through storage controls.".into());
        }
        let _admission = admit()?;
        if controls.restart_scheduled {
            return Ok(json!({"restartScheduled":true}));
        }
        let receipt = startup::restart()?;
        controls.restart_scheduled = true;
        Ok(receipt)
    }
    pub fn status(&self) -> Result<Value, String> {
        let (revision, index) = self.index()?;
        let pending = self.pending()?.map(|p| p.id);
        Ok(
            json!({"revision":revision,"epoch":self.database()?.epoch(),"backups":index.entries,"pendingRestore":pending,"maximumBackups":MAX_BACKUPS-1,"restartRequired":pending.is_some()}),
        )
    }
    fn exact(&self, expected: u64) -> Result<Index, String> {
        let (revision, index) = self.index()?;
        if revision != expected {
            return Err("Backup inventory revision conflict. Reload before continuing.".into());
        }
        Ok(index)
    }
    fn save(&self, expected: u64, index: &Index) -> Result<(), String> {
        index.validate()?;
        let bytes = serde_json::to_vec(index).map_err(|_| "Cannot encode backup inventory.")?;
        self.database()?.commit(&[Change {
            domain: "storage",
            key: "backups",
            expected_revision: expected,
            payload: Some(&bytes),
        }])?;
        Ok(())
    }
    fn create_locked<G>(&self, expected: u64, before_commit: impl FnOnce() -> Result<G, String>) -> Result<Entry, String> {
        let mut index = self.exact(expected)?;
        if index.entries.len() >= MAX_BACKUPS {
            return Err("Backup storage is full. Remove a backup before creating another.".into());
        }
        let id = uuid::Uuid::new_v4().to_string();
        let directory = self.directory(&id)?;
        osg_persistence::check_path(&self.root.join("backups").join(".check"), true)?;
        let mut builder = fs::DirBuilder::new();
        builder.recursive(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&directory).map_err(|_| "Cannot reserve backup bundle.")?;
        let result = self.write_bundle(id, &directory).and_then(|entry| {
            let _admission = before_commit()?;
            index.entries.insert(0, entry.clone());
            self.save(expected, &index)?;
            Ok(entry)
        });
        if result.is_err() {
            let _ = remove_bundle(&directory);
        }
        result
    }
    fn write_bundle(&self, id: String, directory: &Path) -> Result<Entry, String> {
        self.check_create_cancelled()?;
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| "The system clock is unavailable.")?
            .as_millis() as u64;
        // The artwork owner's process lock spans snapshot and referenced-file capture.
        let artwork_lock_path = self.root.join("game-artwork.lock");
        osg_persistence::check_path(&artwork_lock_path, true)?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(artwork_lock_path)
            .map_err(|_| "Cannot lock managed artwork for backup.")?;
        lock.try_lock()
            .map_err(|_| "Managed artwork is busy. Retry the backup.")?;
        let snapshot = directory.join("snapshot.sqlite3");
        self.database()?.backup_excluding(
            &snapshot,
            &[("secrets", "assistant-chat-completions")],
        )?;
        self.check_create_cancelled()?;
        let captured = Database::open_snapshot(&snapshot)?;
        captured.integrity_check()?;
        self.check_create_cancelled()?;
        let assets = assets::collect(&captured, &self.root, directory)?;
        self.check_create_cancelled()?;
        let manifest = Manifest {
            id: id.clone(),
            created_at,
            database_hash: osg_persistence::snapshot_hash(&snapshot)?,
            assets,
        };
        manifest.validate()?;
        let bytes = serde_json::to_vec(&manifest).map_err(|_| "Cannot encode backup manifest.")?;
        if bytes.len() as u64 > MANIFEST_LIMIT {
            return Err("Backup manifest exceeds its byte budget.".into());
        }
        assets::write_new(&directory.join("manifest.json"), &bytes)?;
        Ok(Entry {
            id,
            created_at,
            manifest_hash: assets::digest(&bytes),
        })
    }
    #[cfg(test)]
    fn create(&self, expected: u64) -> Result<Value, String> {
        self.create_admitted(expected, || Ok(()), || Ok(()))
    }

    pub(crate) fn create_admitted<G>(
        &self,
        expected: u64,
        check: impl FnOnce() -> Result<(), String>,
        admit: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let _lock = self
            .controls
            .lock()
            .map_err(|_| "Backup controls are unavailable.")?;
        check()?;
        if self.pending()?.is_some() {
            return Err("Restart Cockpit to finish the queued restore first.".into());
        }
        if self.index()?.1.entries.len() >= MAX_BACKUPS - 1 {
            return Err("Remove a backup before creating another; one slot is reserved for restore rollback.".into());
        }
        self.run_create(expected, admit)
    }
    fn verified(&self, id: &str, expected: u64) -> Result<(PathBuf, Manifest), String> {
        let index = self.exact(expected)?;
        let entry = index
            .entries
            .iter()
            .find(|entry| entry.id == id)
            .ok_or("The saved backup no longer exists.")?;
        let directory = self.directory(id)?;
        let bytes = assets::read(&directory.join("manifest.json"), MANIFEST_LIMIT)?;
        if assets::digest(&bytes) != entry.manifest_hash {
            return Err("The backup manifest changed. Existing data was preserved.".into());
        }
        let manifest: Manifest =
            serde_json::from_slice(&bytes).map_err(|_| "Invalid backup manifest.")?;
        manifest.validate()?;
        if manifest.id != id
            || manifest.created_at != entry.created_at
            || osg_persistence::snapshot_hash(&directory.join("snapshot.sqlite3"))?
                != manifest.database_hash
        {
            return Err(
                "The backup database failed its hash check. Existing data was preserved.".into(),
            );
        }
        Database::open_snapshot(&directory.join("snapshot.sqlite3"))?.integrity_check()?;
        assets::verify(&directory, &manifest)?;
        Ok((directory, manifest))
    }
    pub fn verify(&self, id: &str, expected: u64) -> Result<(), String> {
        let _lock = self
            .controls
            .lock()
            .map_err(|_| "Backup controls are unavailable.")?;
        self.verified(id, expected)?;
        if self.index()?.1.entries.len() >= MAX_BACKUPS {
            return Err("Remove a backup to reserve space for the rollback snapshot.".into());
        }
        if self.pending()?.is_some() {
            return Err("A restore is already queued. Restart Cockpit.".into());
        }
        Ok(())
    }
    pub fn queue(&self, id: &str, expected: u64) -> Result<Value, String> {
        self.queue_admitted(id, expected, || Ok(()), || Ok(()))
    }
    /// Keep inventory stable from verification through native cleanup and the
    /// durable intent. Admission guards returned by the caller cover commit.
    pub(crate) fn queue_admitted<G>(
        &self, id: &str, expected: u64,
        prepare: impl FnOnce() -> Result<(), String>,
        admit: impl FnOnce() -> Result<G, String>,
    ) -> Result<Value, String> {
        let _lock = self
            .controls
            .lock()
            .map_err(|_| "Backup controls are unavailable.")?;
        self.verified(id, expected)?;
        if self.index()?.1.entries.len() >= MAX_BACKUPS {
            return Err("Remove a backup to reserve space for the rollback snapshot.".into());
        }
        if self.pending()?.is_some() {
            return Err("A restore is already queued. Restart Cockpit.".into());
        }
        prepare()?;
        let database = self.database()?;
        let pending = Pending {
            id: id.into(),
            epoch: database.epoch().into(),
            rollback: None,
            recovery_fingerprint: database.recovery_fingerprint()?,
        };
        let bytes = serde_json::to_vec(&pending).map_err(|_| "Cannot encode restore intent.")?;
        let _admission = admit()?;
        database.commit_checked(
            &[Change {
                domain: "storage",
                key: "pending-restore",
                expected_revision: database.revision("storage", "pending-restore")?,
                payload: Some(&bytes),
            }],
            &[osg_persistence::RevisionCheck {
                domain: "storage",
                key: "backups",
                expected_revision: expected,
            }],
        )?;
        Ok(
            json!({"restartRequired":true,"backupId":id,"message":"Runtime stopped. Restart Cockpit to restore this backup. Credentials must be reissued and companions paired again."}),
        )
    }
    pub fn remove(&self, id: &str, expected: u64) -> Result<Value, String> {
        self.remove_admitted(id, expected, || Ok(()))
    }
    pub(crate) fn remove_admitted<G>(&self, id: &str, expected: u64, admit: impl FnOnce() -> Result<G, String>) -> Result<Value, String> {
        let _lock = self
            .controls
            .lock()
            .map_err(|_| "Backup controls are unavailable.")?;
        if self.pending()?.is_some() {
            return Err("Restart Cockpit to finish the queued restore first.".into());
        }
        let mut index = self.exact(expected)?;
        if !index.entries.iter().any(|entry| entry.id == id) {
            return Err("The saved backup no longer exists.".into());
        }
        self.observe_operation("removing", || {
            index.entries.retain(|entry| entry.id != id);
            let _admission = admit()?;
            self.save(expected, &index)?;
            self.publish_observation("cleaning-up");
            // Retire authority before physical cleanup. If cleanup fails, the unreferenced
            // bundle remains inert for inspection. No recursive delete follows a link.
            let directory = self.directory(id)?;
            let removed = if directory.exists() {
                remove_bundle(&directory).is_ok()
            } else {
                true
            };
            Ok(json!({"status":self.status()?,"filesRemoved":removed}))
        })
    }
}
fn remove_bundle(directory: &Path) -> Result<(), String> {
    osg_persistence::check_path(&directory.join("manifest.json"), false)?;
    for entry in fs::read_dir(directory).map_err(|_| "Cannot inspect retired backup.")? {
        let path = entry.map_err(|_| "Cannot inspect retired backup.")?.path();
        if path.file_name().is_some_and(|name| name == "assets") {
            osg_persistence::check_path(&path.join(".check"), false)?;
            for entry in fs::read_dir(&path).map_err(|_| "Cannot inspect retired assets.")? {
                let file = entry.map_err(|_| "Cannot inspect retired assets.")?.path();
                osg_persistence::check_path(&file, false)?;
                fs::remove_file(file).map_err(|_| "Cannot remove retired asset.")?;
            }
            fs::remove_dir(path).map_err(|_| "Cannot remove retired assets.")?;
        } else {
            osg_persistence::check_path(&path, false)?;
            fs::remove_file(path).map_err(|_| "Cannot remove retired backup file.")?;
        }
    }
    fs::remove_dir(directory).map_err(|_| "Cannot remove retired backup directory.".into())
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    #[test]
    fn restore_pins_verified_inventory_through_preparation_and_checks_final_admission() {
        let directory = crate::test_directory();
        let database = Database::open(directory.path().join("cockpit.sqlite3")).unwrap();
        let runtime = Runtime::fixture(database.clone(), directory.path().to_owned());
        let created = runtime.create(0).unwrap();
        let id = created["backup"]["id"].as_str().unwrap();
        let prepared = std::cell::Cell::new(false);
        assert!(runtime.queue_admitted(id, 0, || { prepared.set(true); Ok(()) }, || Ok(())).is_err());
        assert!(!prepared.get(), "stale inventory cannot stop the runtime");
        let denied = runtime.queue_admitted(id, 1, || {
            assert!(runtime.controls.try_lock().is_err(), "verified inventory remains reserved during cleanup");
            prepared.set(true);
            Ok(())
        }, || -> Result<(), String> { Err("approval expired during cleanup".into()) });
        assert_eq!(denied.unwrap_err(), "approval expired during cleanup");
        assert!(prepared.get());
        assert!(database.read("storage", "pending-restore").unwrap().is_none());
        assert_eq!(runtime.status().unwrap()["revision"], 1);
        runtime.queue_admitted(id, 1, || Ok(()), || Ok(())).unwrap();
        assert!(database.read("storage", "pending-restore").unwrap().is_some());
    }
}
