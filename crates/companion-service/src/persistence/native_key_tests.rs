//! Exercise key management with an isolated credential, never the default OS backend.
use super::{key_creation_lock_at, read_native_key};
use keyring::{mock::MockCredential, Entry, Error};
use std::os::unix::fs::{symlink, PermissionsExt};
use std::{fs, path::Path};

fn credential() -> Entry {
    Entry::new_with_credential(Box::new(MockCredential::default()))
}

#[test]
fn existing_data_requires_a_key_and_new_stores_reuse_the_first_key() {
    let entry = credential();
    assert!(read_native_key(&entry, false).is_err());
    assert!(matches!(entry.get_secret(), Err(Error::NoEntry)));

    let created = read_native_key(&entry, true).unwrap();
    assert_eq!(created.len(), 32);
    for allow_creation in [false, true] {
        let reopened = read_native_key(&entry, allow_creation).unwrap();
        assert_eq!(reopened.as_slice(), created.as_slice());
    }
}

#[test]
fn invalid_or_temporarily_unavailable_entries_are_never_replaced() {
    let entry = credential();
    entry.set_secret(b"incomplete").unwrap();
    assert!(read_native_key(&entry, true).is_err());
    assert_eq!(entry.get_secret().unwrap(), b"incomplete");

    entry.set_secret(&[7; 32]).unwrap();
    let mock: &MockCredential = entry.get_credential().downcast_ref().unwrap();
    mock.set_error(Error::Invalid("fixture".into(), "unavailable".into()));
    assert!(read_native_key(&entry, true).is_err());
    assert_eq!(entry.get_secret().unwrap(), [7; 32]);
}

fn lock_directory(root: &Path) -> std::path::PathBuf {
    root.join("org.opensimgear.companion-native-state")
}

#[test]
fn lock_excludes_other_writers_until_release_and_restricts_directory_access() {
    let root = tempfile::tempdir().unwrap();
    let owner = key_creation_lock_at(root.path()).unwrap();
    let directory = lock_directory(root.path());
    assert_eq!(
        fs::metadata(&directory).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let contender = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(directory.join("key-creation.lock"))
        .unwrap();
    assert!(fs2::FileExt::try_lock_exclusive(&contender).is_err());
    drop(owner);
    fs2::FileExt::try_lock_exclusive(&contender).unwrap();
    drop(contender);
    key_creation_lock_at(root.path()).unwrap();
}

#[test]
fn key_creation_rejects_indirect_directories_and_files_without_writing_the_target() {
    let root = tempfile::tempdir().unwrap();
    let directory = lock_directory(root.path());
    let target = tempfile::tempdir().unwrap();
    symlink(target.path(), &directory).unwrap();
    assert!(key_creation_lock_at(root.path()).is_err());
    assert_eq!(fs::read_dir(target.path()).unwrap().count(), 0);

    let local = tempfile::tempdir().unwrap();
    let local_directory = lock_directory(local.path());
    fs::create_dir(&local_directory).unwrap();
    let leaf = target.path().join("unrelated");
    fs::write(&leaf, b"untouched").unwrap();
    symlink(&leaf, local_directory.join("key-creation.lock")).unwrap();
    assert!(key_creation_lock_at(local.path()).is_err());
    assert_eq!(fs::read(&leaf).unwrap(), b"untouched");
}
