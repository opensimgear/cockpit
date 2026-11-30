use super::*;

#[derive(Clone)]
pub(crate) struct RemovalPlan {
    target: PathBuf,
    receipts: Vec<Value>,
}

pub(crate) fn removal_plan(target: &Path, work: &Path) -> Result<RemovalPlan, String> {
    let target = checked_target(target)?;
    let ledger = recovery::Ledger::inspect(work)?;
    if ledger.pending.is_some() {
        return Err("Recover the interrupted DCS integration operation before removing it.".into());
    }
    let receipts = ledger.completed(&target, work)?;
    if receipts.is_empty() {
        return Err("This DCS-BIOS installation was not installed by Cockpit.".into());
    }
    // Earlier receipts describe the state reached only after newer receipts
    // have been restored. The removal loop validates each at that boundary.
    removal_preflight(work, &receipts[0].2)?;
    Ok(RemovalPlan { target, receipts: receipts.into_iter().map(|(_, _, receipt)| receipt).collect() })
}

pub(crate) fn remove_planned(
    target: &Path,
    work: &Path,
    approval: Option<(&RemovalPlan, &Path, u64)>,
    check: impl Fn() -> bool,
    progress: impl Fn(&str, u8),
    write_boundary: impl Fn() -> Result<(), String>,
    mut admit: impl FnMut(&mut dyn FnMut() -> Result<(), String>) -> Result<(), String>,
    recheck: impl Fn() -> Result<(), String>,
) -> Result<(), String> {
    let mut ledger = recovery::Ledger::open(work)?;
    if ledger.pending().is_some() {
        return Err("Recover the interrupted DCS integration operation before removing it.".into());
    }
    let receipts = ledger.completed(target, work)?;
    let settings = if let Some((plan, settings_path, revision)) = approval {
        let settings_db = osg_persistence::Database::for_namespace(settings_path)?;
        let evidence_db = osg_persistence::Database::for_namespace(&work.join(JOURNAL))?;
        if settings_db.path() != evidence_db.path() || settings_db.epoch() != evidence_db.epoch() {
            return Err("Approved DCS removal requires shared settings and recovery storage.".into());
        }
        let current = receipts.iter().map(|(_, _, receipt)| receipt).collect::<Vec<_>>();
        if checked_target(target)? != plan.target || current != plan.receipts.iter().collect::<Vec<_>>() {
            return Err("The approved DCS removal receipts changed. Request a new approval.".into());
        }
        Some(osg_persistence::RevisionCheck { domain: "games", key: "setup", expected_revision: revision })
    } else {
        None
    };
    if receipts.is_empty() {
        return Err("This DCS-BIOS installation was not installed by Cockpit. Its files were preserved; remove it with its original installer.".into());
    }
    let total = receipts.len();
    for (index, (_, _path, value)) in receipts.into_iter().enumerate() {
        cancelled(&check)?;
        removal_preflight(work, &value)?;
        ledger.verify()?;
        write_boundary()?;
        progress(
            "Restoring DCS export scripts and removing owned integration files",
            (index * 100 / total) as u8,
        );
        // Commit pending intent before touching the installation.
        if index == 0 {
            admit(&mut || {
                cancelled(&check)?;
                ledger.begin_removal_admitted(&value, settings.as_slice(), || {
                    write_boundary()?;
                    recheck()?;
                    cancelled(&check)
                })
            })?;
        } else {
            ledger.begin_removal(&value)?;
        }
        let restored = restore(work, &value, &mut ledger)?;
        if restored["restored"] != true {
            return Err(format!(
                "Integration removal preserved external changes. Recovery is required: {}",
                restored["conflicts"]
            ));
        }
    }
    progress("DCS integration removed", 100);
    Ok(())
}
