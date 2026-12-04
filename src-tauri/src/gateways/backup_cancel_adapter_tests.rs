use super::*;
use std::{path::{Path, PathBuf}, sync::mpsc, time::{Duration, Instant}};

struct PausedCreate<'a> {
    commit: Option<std::sync::MutexGuard<'a, ()>>,
    worker: Option<std::thread::JoinHandle<Value>>,
}

impl PausedCreate<'_> {
    fn is_finished(&self) -> bool { self.worker.as_ref().unwrap().is_finished() }

    fn finish(mut self) -> Value {
        drop(self.commit.take());
        self.worker.take().unwrap().join().expect("backup creation worker")
    }
}

impl Drop for PausedCreate<'_> {
    fn drop(&mut self) {
        // Every assertion/timeout failure releases native admission before join.
        drop(self.commit.take());
        if let Some(worker) = self.worker.take() { let _ = worker.join(); }
    }
}

fn prepared_bundle(root: &Path) -> Option<PathBuf> {
    std::fs::read_dir(root.join("backups")).ok()?.filter_map(Result::ok)
        .map(|entry| entry.path()).find(|directory| {
            std::fs::read(directory.join("manifest.json")).ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok()).is_some()
        })
}

#[test]
fn active_backup_cancel_through_tools_fences_commit_and_retains_exact_replays() {
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR")).join("../.tmp");
    std::fs::create_dir_all(&scratch).unwrap();
    let directory = tempfile::Builder::new().prefix("backup-cancel-adapter-")
        .tempdir_in(scratch.canonicalize().unwrap()).unwrap();
    let database = osg_persistence::Database::open(directory.path().join("cockpit.sqlite3")).unwrap();
    let manager = Arc::new(GatewayManager::mcp_test_manager_with_backup(database, directory.path().to_owned()));
    let tools = Arc::new(crate::mcp_tools::Tools::new(manager.clone()));
    let client = "backup-cancel-adapter-test";
    manager.mcp_authorize_client(&crate::mcp_tools::native_client(client), true);
    let before = tools.call("storage_status", json!({}), client);
    assert_eq!(before["ok"], true, "{before}");
    assert_eq!(before["data"]["revision"], 0);
    let mut events = manager.observations.broker()
        .subscribe("backup-cancel-adapter", "ui", "storage.backups").unwrap();
    let create_args = json!({"expectedRevision":0,"operationId":uuid::Uuid::new_v4().to_string()});
    let creation = PausedCreate {
        commit: Some(manager.storage_commit.lock().unwrap()),
        worker: Some({
            let tools = tools.clone();
            let args = create_args.clone();
            std::thread::spawn(move || tools.call("storage_create", args, client))
        }),
    };
    let ready = (|| -> Result<(String, PathBuf), String> {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut active = None;
        loop {
            while let Some(event) = events.try_recv().map_err(|error| error.to_string())? {
                if let Some(payload) = event.payload.filter(|payload| payload["phase"] == "creating") {
                    active = payload["createId"].as_str().map(str::to_owned);
                }
            }
            if let (Some(id), Some(bundle)) = (active.as_ref(), prepared_bundle(directory.path())) {
                return Ok((id.clone(), bundle));
            }
            if creation.is_finished() { return Err("creation ended before the precommit seam".into()); }
            if Instant::now() >= deadline { return Err("creation did not prepare a bundle before its deadline".into()); }
            std::thread::sleep(Duration::from_millis(1));
        }
    })();
    let (active, bundle) = ready.expect("actual Tools creation reached the blocked native commit");
    let cancel_args = json!({"createId":active,"operationId":uuid::Uuid::new_v4().to_string()});
    let (sent, received) = mpsc::sync_channel(1);
    let cancellation = {
        let tools = tools.clone();
        let args = cancel_args.clone();
        std::thread::spawn(move || {
            let wrong = tools.call("storage_cancel_create", json!({
                "createId":uuid::Uuid::new_v4().to_string(),"operationId":uuid::Uuid::new_v4().to_string(),
            }), client);
            let cancelled = tools.call("storage_cancel_create", args, client);
            sent.send((wrong, cancelled)).unwrap();
        })
    };
    let cancelled = received.recv_timeout(Duration::from_secs(2));
    let pending_before_release = !creation.is_finished();
    let result = creation.finish();
    cancellation.join().expect("backup cancellation worker");
    let (wrong, cancelled) = cancelled.expect("Tools cancellation did not wait for native commit admission");
    assert_eq!(wrong["ok"], false, "{wrong}");
    assert_eq!(cancelled["ok"], true, "{cancelled}");
    assert_eq!(cancelled["data"]["createId"], active);
    assert_eq!(cancelled["data"]["cancelRequested"], true);
    assert!(pending_before_release, "the prepared bundle committed before admission was released");
    assert_eq!(result["ok"], false, "{result}");
    assert_eq!(result["error"]["code"], "cancelled");
    assert!(!bundle.exists(), "cancelled creation retained its private prepared bundle");
    assert_eq!(tools.call("storage_status", json!({}), client), before);
    assert_eq!(std::fs::read_dir(directory.path().join("backups")).unwrap().count(), 0);
    assert_eq!(tools.call("storage_cancel_create", cancel_args.clone(), client), cancelled);
    assert_eq!(tools.call("storage_create", create_args.clone(), client), result);
    let mut changed = cancel_args.clone();
    changed["createId"] = json!(uuid::Uuid::new_v4().to_string());
    assert_eq!(tools.call("storage_cancel_create", changed, client)["error"]["code"], "operation_conflict");
    let creation_receipt = tools.call("operation_status", json!({"operationId":create_args["operationId"]}), client);
    assert_eq!(creation_receipt["data"]["result"], result);
    let cancel_receipt = tools.call("operation_status", json!({"operationId":cancel_args["operationId"]}), client);
    assert_eq!(cancel_receipt["data"]["state"], "completed");
    assert_eq!(cancel_receipt["data"]["result"], cancelled);
    assert_eq!(tools.call("storage_status", json!({}), client), before);
    let terminal = events.try_recv().unwrap().unwrap().payload.unwrap();
    assert_eq!(terminal["phase"], "cancelled");
    assert_eq!(terminal["status"]["revision"], 0);
    assert!(terminal["status"]["backups"].as_array().unwrap().is_empty());
    manager.shutdown();
}
