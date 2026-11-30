use super::{tests::{event, setup}, *};
use std::cell::Cell;

#[test]
fn routine_retention_cannot_shorten_and_approval_detects_aba_changes() {
    let (_root, database) = setup();
    database.activity_settings_save(30).unwrap();
    let observed = database.activity_retention_snapshot().unwrap();
    assert_eq!(observed, (1, 30));
    database.activity_settings_save_checked(30, None, true, || Ok(())).unwrap();
    assert_eq!(database.activity_retention_snapshot().unwrap(), observed);
    let mut old = event("Retained until approval");
    old.occurred_at -= 10 * DAY_MS;
    database.activity_append(&[old]).unwrap();
    assert!(database.activity_settings_save_checked(7, None, true, || Ok(())).unwrap_err().contains("approval"));
    assert_eq!(database.activity_settings().unwrap().retention_days, 30);
    assert_eq!(database.activity_query(&ActivityQuery::default()).unwrap().total, 1);
    database.activity_settings_save(31).unwrap();
    database.activity_settings_save(30).unwrap();
    assert!(database.activity_settings_save_checked(7, Some(observed.0), true, || Ok(()))
        .unwrap_err().contains("revision"));
    let current = database.activity_retention_snapshot().unwrap();
    assert_eq!(current, (3, 30));
    let expired = Cell::new(false);
    let denied = database.activity_settings_save_checked(7, Some(current.0), true, || {
        if expired.replace(true) { Err("Approval expired.".into()) } else { Ok(()) }
    });
    assert!(denied.unwrap_err().contains("expired"));
    assert_eq!(database.activity_retention_snapshot().unwrap(), current);
    assert_eq!(database.activity_query(&ActivityQuery::default()).unwrap().total, 1);
    database.activity_settings_save_checked(7, Some(current.0), true, || Ok(())).unwrap();
    assert_eq!(database.activity_retention_snapshot().unwrap(), (4, 7));
    assert_eq!(database.activity_query(&ActivityQuery::default()).unwrap().total, 0);
}

#[test]
fn existing_retention_table_gets_revision_tracking_at_boot() {
    let (_root, database) = setup();
    database.activity_settings_save(30).unwrap();
    let connection = database.connection().unwrap();
    connection.execute_batch("DROP TRIGGER activity_retention_changed; DROP TABLE activity_retention_revision;").unwrap();
    drop(connection);
    let reopened = Database::open(database.path()).unwrap();
    assert_eq!(reopened.activity_retention_snapshot().unwrap(), (0, 30));
    reopened.activity_settings_save(31).unwrap();
    assert_eq!(reopened.activity_retention_snapshot().unwrap(), (1, 31));
}
