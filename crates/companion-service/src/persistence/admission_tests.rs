//! An adapter using the default admission methods must protect both the record and archive.
use super::{HostSnapshot, HostSnapshotStore};
use std::{collections::BTreeSet, sync::Mutex};

#[derive(Default)]
struct Fixture {
    state: Mutex<(Vec<u8>, Vec<u8>)>,
}

impl HostSnapshotStore for Fixture {
    fn read_host_snapshot(&self) -> Result<HostSnapshot, String> {
        let state = self.state.lock().unwrap();
        Ok(HostSnapshot {
            state: Some(state.0.clone().into()),
            content: Some(state.1.clone()),
        })
    }

    fn write_host_snapshot(&self, state: &[u8], content: &[u8]) -> Result<(), String> {
        *self.state.lock().unwrap() = (state.to_vec(), content.to_vec());
        Ok(())
    }

    fn write_host_record(&self, state: &[u8]) -> Result<(), String> {
        self.state.lock().unwrap().0 = state.to_vec();
        Ok(())
    }

    fn retained_publications(&self) -> Result<BTreeSet<String>, String> {
        Ok(BTreeSet::from(["retained".into()]))
    }
}

fn assert_snapshot(store: &Fixture, state: &[u8], content: &[u8]) {
    let saved = store.read_host_snapshot().unwrap();
    assert_eq!(saved.state.unwrap().as_slice(), state);
    assert_eq!(saved.content.unwrap(), content);
}

#[test]
fn rejected_changes_preserve_both_record_and_archive_and_approved_updates_are_scoped() {
    let store = Fixture::default();
    store.write_host_snapshot(b"first", b"archive").unwrap();
    let mut deny = || Err("withdrawn".into());
    assert_eq!(
        store
            .write_host_record_admitted(b"second", &mut deny)
            .unwrap_err(),
        "withdrawn"
    );
    assert_eq!(
        store
            .write_host_snapshot_admitted(b"second", b"new", &mut deny)
            .unwrap_err(),
        "withdrawn"
    );
    assert_snapshot(&store, b"first", b"archive");

    store
        .write_host_record_admitted(b"second", &mut || Ok(()))
        .unwrap();
    assert_snapshot(&store, b"second", b"archive");
}

#[test]
fn prune_requires_current_references_before_consuming_approval() {
    let store = Fixture::default();
    store.write_host_snapshot(b"first", b"archive").unwrap();
    let stale = BTreeSet::from(["previous".into()]);
    let rejected = store.write_host_prune_admitted(b"second", b"pruned", &stale, &mut || {
        panic!("A stale preview must not consume approval")
    });
    assert!(rejected.is_err());
    assert_snapshot(&store, b"first", b"archive");

    let references = store.retained_publications().unwrap();
    store
        .write_host_prune_admitted(b"second", b"pruned", &references, &mut || Ok(()))
        .unwrap();
    assert_snapshot(&store, b"second", b"pruned");
}
