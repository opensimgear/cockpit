//! Same-session exclusion and durable Stop evidence without sending input.
use super::{redacted, run_token, Coordinator, Scope};

pub fn lifecycle(evidence: &str) -> Result<(), String> {
    if !osg_desktop_output::qualification_gate() {
        return Err(
            "Use an explicit Windows debug acceptance build for worker lifecycle acceptance."
                .into(),
        );
    }
    let directory = std::env::current_dir()
        .map_err(|e| e.to_string())?
        .join("crates/desktop-output/target/receiver-acceptance");
    std::fs::create_dir_all(&directory).map_err(|e| e.to_string())?;
    let mut checks = Vec::new();
    for cycle in 0..3 {
        let path = directory.join(format!("lifecycle-owned-{cycle}.json"));
        let owner = run_token(90 + cycle);
        let mut coordinator = Coordinator::spawn_with_owned_journal(
            true,
            true,
            path.clone(),
            owner.clone(),
            Some(Scope::DesktopWide),
        )?;
        let exclusive = Coordinator::spawn(true, true)
            .err()
            .is_some_and(|e| e.contains("Another Cockpit process owns keyboard and mouse output"));
        if !exclusive {
            return Err("A concurrent same-session native worker was not excluded.".into());
        }
        coordinator.stop_all()?;
        // The anchor is no longer a JSON file. Verify the committed bytes
        // and revision so an identical rewrite cannot pass this assertion.
        let before = osg_persistence::Evidence::open(
            &path,
            "recovery-desktop",
            osg_desktop_output::coordinator::MAX_JOURNAL_BYTES,
        )?;
        if before.payload().is_none() {
            return Err("Stop did not persist the native journal.".into());
        }
        coordinator.stop_all()?;
        before
            .verify()
            .map_err(|error| format!("Repeated Stop changed the clean native journal: {error}"))?;
        drop(coordinator);
        let record = Coordinator::inspect_owned_journal(&path, &owner, Some(&Scope::DesktopWide))?;
        if record.uncertain
            || !record.cleanup_complete
            || !record.held.is_empty()
            || record.in_flight.is_some()
        {
            return Err("Stop/drop left a spurious interrupted native journal.".into());
        }
        let lock = osg_desktop_output::windows::SessionLock::acquire()?;
        drop(lock);
        let wrong_owner_rejected =
            Coordinator::inspect_owned_journal(&path, &run_token(100), Some(&Scope::DesktopWide))
                .is_err();
        if !wrong_owner_rejected {
            return Err("A clean journal lost its immutable native session owner.".into());
        }
        checks.push(serde_json::json!({"cycle":cycle,"secondWorkerExcluded":exclusive,"repeatedStopInert":true,"cleanJournal":redacted(record),"sessionLockReacquiredAfterDrop":true,"wrongOwnerRejectedAfterCleanStop":wrong_owner_rejected}));
    }
    let value = serde_json::json!({"experiment":"same-executable native worker stop/drop/reacquire regression","nativeInputSubmitted":false,"productionQualified":false,"platformGateOpen":osg_desktop_output::qualification_gate(),"checks":checks});
    std::fs::write(
        evidence,
        serde_json::to_vec_pretty(&value).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    println!("Verified three native worker Stop/drop/reacquire cycles without submitting input: {evidence}");
    Ok(())
}
