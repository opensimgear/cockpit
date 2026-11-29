use super::*;

const SELECT_EPOCH: &str = "SELECT epoch FROM incarnation WHERE singleton=1";

#[test]
fn exclusive_writer_is_retryable_instead_of_an_incompatible_layout() {
    let directory = crate::test_directory();
    let database = Database::open(directory.path().join("epoch.sqlite3")).unwrap();
    let reader = database.connection().unwrap();
    reader.busy_timeout(Duration::ZERO).unwrap();
    let writer = database.connection().unwrap();
    let before = read(&reader).unwrap();
    writer.execute_batch("BEGIN EXCLUSIVE").unwrap();
    let error = reader
        .query_row(SELECT_EPOCH, [], |row| row.get::<_, String>(0))
        .unwrap_err();
    assert_eq!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseBusy)
    );
    assert!(read(&reader).unwrap_err().contains("busy; retry"));
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(read(&reader).unwrap(), before);
    database.integrity_check().unwrap();
}

#[test]
fn locked_incarnation_table_is_retryable_instead_of_an_incompatible_layout() {
    let directory = crate::test_directory();
    let database = Database::open(directory.path().join("epoch.sqlite3")).unwrap();
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_SHARED_CACHE;
    let reader = Connection::open_with_flags(database.path(), flags).unwrap();
    let writer = Connection::open_with_flags(database.path(), flags).unwrap();
    let before = read(&reader).unwrap();
    writer
        .execute_batch("BEGIN IMMEDIATE; UPDATE incarnation SET epoch=epoch WHERE singleton=1")
        .unwrap();
    let error = reader
        .query_row(SELECT_EPOCH, [], |row| row.get::<_, String>(0))
        .unwrap_err();
    assert_eq!(
        error.sqlite_error_code(),
        Some(rusqlite::ErrorCode::DatabaseLocked)
    );
    assert!(read(&reader).unwrap_err().contains("busy; retry"));
    writer.execute_batch("ROLLBACK").unwrap();
    assert_eq!(read(&reader).unwrap(), before);
}

#[test]
fn missing_or_malformed_incarnation_layout_still_requires_a_fresh_database() {
    for sql in [
        "",
        "CREATE TABLE incarnation(singleton INTEGER)",
        "CREATE TABLE incarnation(singleton INTEGER, epoch)",
        "CREATE TABLE incarnation(singleton INTEGER, epoch); INSERT INTO incarnation VALUES(1,NULL)",
        "CREATE TABLE incarnation(singleton INTEGER, epoch); INSERT INTO incarnation VALUES(1,42)",
        "CREATE TABLE incarnation(singleton INTEGER, epoch); INSERT INTO incarnation VALUES(1,CAST(x'80' AS TEXT))",
    ] {
        let connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(sql).unwrap();
        let error = read(&connection).unwrap_err();
        assert!(error.contains("fresh database"), "{sql}: {error}");
    }
}

#[test]
fn corrupt_storage_keeps_the_preserve_and_restore_diagnostic() {
    let directory = crate::test_directory();
    let path = directory.path().join("corrupt.sqlite3");
    let bytes = b"preserve this invalid database";
    std::fs::write(&path, bytes).unwrap();
    let connection = Connection::open(&path).unwrap();
    assert!(read(&connection).unwrap_err().contains("corrupt; preserve"));
    assert_eq!(std::fs::read(path).unwrap(), bytes);
}
