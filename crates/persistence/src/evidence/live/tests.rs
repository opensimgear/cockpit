use super::*;
use crate::Change;

fn store() -> (tempfile::TempDir, Evidence) {
    let directory = crate::test_directory();
    let mut evidence = Evidence::open_live(&directory.path().join("run.json"), "live", 32).unwrap();
    evidence.write(b"intent").unwrap();
    (directory, evidence)
}

#[test]
fn repeated_verification_reuses_validated_connection_and_observes_fresh_commits() {
    let (_directory, evidence) = store();
    let opens = crate::connection::OPEN_ATTEMPTS.with(|attempts| attempts.get());
    for _ in 0..100 {
        evidence.verify().unwrap();
    }
    assert_eq!(
        crate::connection::OPEN_ATTEMPTS.with(|attempts| attempts.get()),
        opens
    );
    // Identical bytes still consume a revision, so an equal-byte rewrite must
    // invalidate the old authority even though the cached statement is reused.
    evidence
        .database
        .commit(&[Change {
            domain: "live",
            key: &evidence.key,
            expected_revision: 1,
            payload: Some(b"intent"),
        }])
        .unwrap();
    assert!(evidence
        .verify()
        .unwrap_err()
        .contains("changed externally"));
}

#[test]
fn writes_reuse_the_checked_connection_and_remain_visible_after_reopen() {
    let (directory, mut evidence) = store();
    let opens = crate::connection::OPEN_ATTEMPTS.with(|attempts| attempts.get());
    for payload in [b"second".as_slice(), b"third"] {
        evidence.write(payload).unwrap();
        evidence.verify().unwrap();
    }
    assert_eq!(
        crate::connection::OPEN_ATTEMPTS.with(|attempts| attempts.get()),
        opens
    );
    let live = evidence.live.as_ref().unwrap().lock().unwrap();
    let synchronous: i64 = live
        .connection
        .pragma_query_value(None, "synchronous", |row| row.get(0))
        .unwrap();
    let journal: String = live
        .connection
        .pragma_query_value(None, "journal_mode", |row| row.get(0))
        .unwrap();
    assert_eq!((synchronous, journal.as_str()), (2, "delete"));
    drop(live);
    drop(evidence);
    let fresh = Evidence::open(&directory.path().join("run.json"), "live", 32).unwrap();
    assert_eq!(fresh.payload(), Some(b"third".as_slice()));
    assert_eq!(fresh.revision, 3);
}

#[test]
fn retained_writer_rejects_layout_changes_and_restores_the_short_read_budget() {
    let (_directory, mut evidence) = store();
    let writer = evidence.database.connection().unwrap();
    writer
        .execute("CREATE TABLE external_layout(value)", [])
        .unwrap();
    assert!(evidence
        .write(b"overwrite")
        .unwrap_err()
        .contains("layout or journal mode"));
    let live = evidence.live.as_ref().unwrap().lock().unwrap();
    let timeout: i64 = live
        .connection
        .pragma_query_value(None, "busy_timeout", |row| row.get(0))
        .unwrap();
    assert_eq!(timeout, 5);
    drop(live);
    evidence.verify().unwrap();
    assert_eq!(
        evidence
            .database
            .read("live", &evidence.key)
            .unwrap()
            .unwrap()
            .payload,
        b"intent"
    );
}

#[test]
fn retained_writer_rejects_external_journal_mode_changes() {
    let (_directory, mut evidence) = store();
    let writer = evidence.database.connection().unwrap();
    let mode: String = writer
        .query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
    assert!(evidence
        .write(b"overwrite")
        .unwrap_err()
        .contains("layout or journal mode"));
    evidence.verify().unwrap();
}

#[test]
fn payload_edits_and_tombstones_are_rejected_without_holding_a_snapshot() {
    let (directory, mut evidence) = store();
    let writer = evidence.database.connection().unwrap();
    writer
        .execute(
            "UPDATE records SET payload=?1 WHERE domain='live'",
            [b"edited".as_slice()],
        )
        .unwrap();
    assert!(evidence.verify().is_err());
    assert!(evidence.write(b"overwrite").is_err());
    evidence = Evidence::open_live(&directory.path().join("run.json"), "live", 32).unwrap();
    evidence
        .database
        .commit(&[Change {
            domain: "live",
            key: &evidence.key,
            expected_revision: 1,
            payload: None,
        }])
        .unwrap();
    assert!(evidence.verify().is_err());
    let mut tombstone = Evidence::open_live(&directory.path().join("run.json"), "live", 32).unwrap();
    assert!(tombstone.payload().is_none());
    tombstone.verify().unwrap();
    tombstone.write(b"restored").unwrap();
    tombstone.verify().unwrap();
    assert_eq!(tombstone.payload(), Some(b"restored".as_slice()));
}

#[test]
fn existing_record_update_checks_exact_revision_and_payload_inside_the_writer() {
    let (_directory, evidence) = store();
    let writer = evidence.database.connection().unwrap();
    let mut live = evidence.live.as_ref().unwrap().lock().unwrap();
    for (revision, payload) in [(1_i64, b"edited".as_slice()), (2, b"intent")] {
        // Exercise changes committed after the live writer's read preflight.
        writer
            .execute(
                "UPDATE records SET revision=?1,payload=?2 WHERE domain='live'",
                params![revision, payload],
            )
            .unwrap();
        let prior = PayloadCheck {
            domain: "live",
            key: &evidence.key,
            expected_revision: evidence.revision,
            expected_payload: evidence.payload(),
        };
        let change = Change {
            domain: prior.domain,
            key: prior.key,
            expected_revision: prior.expected_revision,
            payload: Some(b"replacement"),
        };
        assert!(live
            .commit(&evidence.database, change, prior, &[], || Ok(()))
            .unwrap_err()
            .contains("changed externally"));
        let record = evidence.database.read("live", &evidence.key).unwrap().unwrap();
        assert_eq!(
            (record.revision, record.payload.as_slice()),
            (revision as u64, payload),
        );
    }
}

#[test]
fn malformed_null_revision_cannot_impersonate_absent_evidence() {
    let directory = crate::test_directory();
    let evidence = Evidence::open_live(&directory.path().join("run.json"), "live", 32).unwrap();
    let writer = evidence.database.connection().unwrap();
    writer
        .execute_batch(
            "ALTER TABLE records RENAME TO retired_records;
        CREATE TABLE records(domain TEXT,key TEXT,revision INTEGER,payload BLOB);",
        )
        .unwrap();
    writer
        .execute(
            "INSERT INTO records VALUES('live',?1,NULL,NULL)",
            [&evidence.key],
        )
        .unwrap();
    assert!(evidence.verify().is_err());
}

#[test]
fn writer_reservation_allows_reads_and_exclusive_lock_uses_short_busy_budget() {
    let (_directory, evidence) = store();
    let writer = evidence.database.connection().unwrap();
    writer.execute_batch("BEGIN IMMEDIATE").unwrap();
    evidence.verify().unwrap();
    writer.execute_batch("ROLLBACK; BEGIN EXCLUSIVE").unwrap();
    // Verify the actual SQLite policy, avoiding a wall-clock timing assertion
    // whose result would depend on whether the CI worker was descheduled.
    let reader = evidence.live.as_ref().unwrap().lock().unwrap();
    assert_eq!(
        reader
            .connection
            .pragma_query_value(None, "busy_timeout", |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
    drop(reader);
    assert!(evidence.verify().unwrap_err().contains("busy"));
    writer.execute_batch("ROLLBACK").unwrap();
    evidence.verify().unwrap();
}

#[test]
fn epoch_and_sidecar_indirection_revoke_live_authority() {
    let (_directory, evidence) = store();
    let writer = evidence.database.connection().unwrap();
    writer
        .execute(
            "UPDATE incarnation SET epoch='00000000000000000000000000000000'",
            [],
        )
        .unwrap();
    assert!(evidence
        .verify()
        .unwrap_err()
        .contains("restored or replaced"));
    let (_directory, mut evidence) = store();
    let mut journal = evidence.database.path().as_os_str().to_os_string();
    journal.push("-journal");
    std::fs::create_dir(&journal).unwrap();
    assert!(evidence.verify().is_err());
    assert!(evidence.write(b"overwrite").is_err());
}

#[test]
fn retained_connection_fences_database_replacement_even_with_identical_epoch_and_bytes() {
    let (directory, evidence) = store();
    let replacement = directory.path().join("replacement.sqlite3");
    evidence.database.backup(&replacement).unwrap();
    let path = evidence.database.path().to_owned();
    let retired = directory.path().join("retired.sqlite3");
    #[cfg(windows)]
    {
        // The bundled Windows VFS denies FILE_SHARE_DELETE for the lifetime of
        // the open connection; replacement cannot get past the OS handle.
        assert!(std::fs::rename(&path, &retired).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        evidence.verify().unwrap();
        drop(evidence);
        std::fs::rename(directory.path().join("cockpit.sqlite3"), retired).unwrap();
    }
    #[cfg(unix)]
    {
        let mut evidence = evidence;
        std::fs::rename(&path, &retired).unwrap();
        assert!(evidence.verify().is_err());
        std::fs::rename(replacement, &path).unwrap();
        assert!(evidence
            .verify()
            .unwrap_err()
            .contains("removed or replaced"));
        assert!(evidence
            .write(b"overwrite")
            .unwrap_err()
            .contains("removed or replaced"));
        let fresh = Evidence::open(&directory.path().join("run.json"), "live", 32).unwrap();
        assert_eq!(fresh.payload(), Some(b"intent".as_slice()));
    }
}

#[test]
fn database_parent_replacement_cannot_leave_old_connection_authoritative() {
    let directory = crate::test_directory();
    let parent = directory.path().join("owned");
    let retired = directory.path().join("retired");
    std::fs::create_dir(&parent).unwrap();
    // Control: this parent can be renamed before any live SQLite handle exists.
    std::fs::rename(&parent, &retired).unwrap();
    std::fs::rename(&retired, &parent).unwrap();
    let mut evidence = Evidence::open_live(&parent.join("run.json"), "live", 32).unwrap();
    evidence.write(b"intent").unwrap();
    let backup = directory.path().join("replacement.sqlite3");
    evidence.database.backup(&backup).unwrap();
    #[cfg(windows)]
    {
        assert!(std::fs::rename(&parent, &retired).is_err());
        evidence.verify().unwrap();
        drop(evidence);
        std::fs::rename(&parent, &retired).unwrap();
    }
    #[cfg(unix)]
    {
        std::fs::rename(&parent, &retired).unwrap();
        assert!(evidence.verify().is_err());
        std::fs::create_dir(&parent).unwrap();
        std::fs::copy(backup, parent.join("cockpit.sqlite3")).unwrap();
        assert!(evidence.verify().is_err());
    }
}

#[test]
#[ignore = "manual latency comparison; reports measurements without a scheduler-sensitive threshold"]
fn live_verification_latency() {
    let directory = crate::test_directory();
    let anchor = directory
        .path()
        .join("native/config/output/session/run.json");
    let mut regular = Evidence::open(&anchor, "benchmark", 8192).unwrap();
    regular.write(&vec![b'x'; 8192]).unwrap();
    let live = Evidence::open_live(&anchor, "benchmark", 8192).unwrap();
    let mut regular_us = Vec::new();
    let mut live_us = Vec::new();
    for _ in 0..300 {
        let started = std::time::Instant::now();
        regular.verify().unwrap();
        regular_us.push(started.elapsed().as_micros());
        let started = std::time::Instant::now();
        live.verify().unwrap();
        live_us.push(started.elapsed().as_micros());
    }
    regular_us.sort_unstable();
    live_us.sort_unstable();
    println!(
        "verification microseconds p50/p95/max: fresh={}/{}/{} live={}/{}/{}",
        regular_us[150], regular_us[285], regular_us[299], live_us[150], live_us[285], live_us[299]
    );
}
