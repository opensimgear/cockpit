use super::*;
use std::{
    sync::mpsc::{self, Receiver},
    time::Duration,
};

fn watched(paths: &[PathBuf]) -> (Watch, Receiver<Result<Event, String>>) {
    let (send, receive) = mpsc::channel();
    let mut watch = Watch::new(Arc::new(move |change| {
        let _ = send.send(change);
    }))
    .unwrap();
    watch.replace(paths).unwrap();
    (watch, receive)
}

fn changed(receive: &Receiver<Result<Event, String>>) {
    receive
        .recv_timeout(Duration::from_secs(5))
        .expect("native source notification")
        .unwrap();
}

#[track_caller]
fn quiet(receive: &Receiver<Result<Event, String>>) {
    let notification = receive.recv_timeout(Duration::from_millis(150));
    assert!(matches!(
        notification,
        Err(mpsc::RecvTimeoutError::Timeout)
    ), "unexpected native source notification: {notification:?}");
}

fn settled(receive: &Receiver<Result<Event, String>>) {
    while let Ok(change) = receive.recv_timeout(Duration::from_millis(100)) {
        change.unwrap();
    }
}

#[test]
fn native_writes_creation_rename_and_deletion_wake() {
    let directory = crate::test_directory();
    let target = directory.path().join("selected.png");
    let (mut watch, receive) = watched(std::slice::from_ref(&target));
    fs::write(&target, b"first").unwrap();
    changed(&receive);
    watch.replace(std::slice::from_ref(&target)).unwrap();
    settled(&receive);
    fs::write(&target, b"updated").unwrap();
    changed(&receive);
    settled(&receive);
    let staged = directory.path().join("staged.png");
    fs::write(&staged, b"replacement").unwrap();
    // Windows rename cannot overwrite the destination; remove before rename.
    fs::remove_file(&target).unwrap();
    changed(&receive);
    settled(&receive);
    fs::rename(&staged, &target).unwrap();
    changed(&receive);
    watch.replace(std::slice::from_ref(&target)).unwrap();
    settled(&receive);
    fs::remove_file(&target).unwrap();
    changed(&receive);
}

#[test]
fn unrelated_database_and_artwork_files_do_not_wake() {
    let directory = crate::test_directory();
    let target = directory.path().join("selected.png");
    // App root is an exact target, not permission to invalidate every descendant.
    let (_watch, receive) = watched(&[directory.path().into(), target]);
    fs::write(directory.path().join("state.sqlite"), b"unrelated").unwrap();
    fs::write(directory.path().join("other.png"), b"unrelated").unwrap();
    quiet(&receive);
}

#[test]
fn deleted_and_recreated_parent_is_rearmed_before_next_baseline() {
    let directory = crate::test_directory();
    let parent = directory.path().join("artwork");
    fs::create_dir(&parent).unwrap();
    let target = parent.join("selected.png");
    let paths = vec![parent.clone(), target.clone()];
    let (mut watch, receive) = watched(&paths);
    fs::remove_dir(&parent).unwrap();
    changed(&receive);
    watch.replace(&paths).unwrap();
    settled(&receive);
    fs::create_dir(&parent).unwrap();
    changed(&receive);
    watch.replace(&paths).unwrap();
    settled(&receive);
    fs::write(target, b"recreated").unwrap();
    changed(&receive);
}

#[test]
fn missing_nested_parents_advance_from_nearest_existing_ancestor() {
    let directory = crate::test_directory();
    let first = directory.path().join("generated");
    let second = first.join("images");
    let target = second.join("selected.png");
    let (mut watch, receive) = watched(std::slice::from_ref(&target));
    fs::create_dir(&first).unwrap();
    changed(&receive);
    watch.replace(std::slice::from_ref(&target)).unwrap();
    settled(&receive);
    fs::create_dir(&second).unwrap();
    changed(&receive);
    watch.replace(std::slice::from_ref(&target)).unwrap();
    settled(&receive);
    fs::write(target, b"new").unwrap();
    changed(&receive);
}

#[test]
fn replacement_drops_old_targets_and_empty_configuration_stops_changes() {
    let directory = crate::test_directory();
    let old = directory.path().join("old.png");
    let new = directory.path().join("new.png");
    let (mut watch, receive) = watched(std::slice::from_ref(&old));
    assert!(watch.replace(&[PathBuf::from("relative.png")]).is_err());
    fs::write(&old, b"retained after failed configuration").unwrap();
    changed(&receive);
    settled(&receive);
    watch.replace(std::slice::from_ref(&new)).unwrap();
    fs::write(&old, b"old").unwrap();
    quiet(&receive);
    fs::write(&new, b"new").unwrap();
    changed(&receive);
    watch.replace(&[]).unwrap();
    // Notifications delivered before retirement can remain queued. Drain them
    // before testing a new write against the empty configuration.
    settled(&receive);
    fs::write(new, b"changed again").unwrap();
    quiet(&receive);
}

#[test]
fn configuration_rejects_invalid_paths_and_explicit_bounds_without_truncation() {
    let directory = crate::test_directory();
    assert!(configuration(&[PathBuf::from("relative.png")]).is_err());
    assert!(configuration(&[directory.path().join("../escape.png")]).is_err());
    assert!(
        configuration(&vec![directory.path().into(); MAX_TARGETS + 1])
            .unwrap_err()
            .contains("target limit")
    );
    let paths = (0..MAX_DIRECTORIES + 1)
        .map(|index| {
            let parent = directory.path().join(format!("art-{index}"));
            fs::create_dir(&parent).unwrap();
            parent.join("selected.png")
        })
        .collect::<Vec<_>>();
    assert!(configuration(&paths)
        .unwrap_err()
        .contains("directory limit"));
    let file = directory.path().join("file");
    fs::write(&file, b"not a folder").unwrap();
    assert!(configuration(&[file.join("selected.png")]).is_err());
}

#[test]
fn callback_reports_loss_and_ignores_access() {
    use notify::event::{AccessKind, CreateKind, Flag};
    let directory = crate::test_directory();
    let target = directory.path().join("selected.png");
    let targets = TargetFilter {
        children: None,
        paths: BTreeSet::from([comparison_path(&target)]),
        directories: BTreeSet::new(),
        tree: None,
    };
    let (send, receive) = mpsc::channel();
    let callback: Changed = Arc::new(move |change| {
        send.send(change).unwrap();
    });
    dispatch(
        Ok(Event::new(EventKind::Access(AccessKind::Any)).add_path(target.clone())),
        &targets,
        &callback,
    );
    assert!(receive.try_recv().is_err());
    dispatch(
        Ok(Event::new(EventKind::Create(CreateKind::File)).add_path(target)),
        &targets,
        &callback,
    );
    assert!(receive.try_recv().unwrap().is_ok());
    dispatch(
        Ok(Event::new(EventKind::Any).set_flag(Flag::Rescan)),
        &targets,
        &callback,
    );
    assert!(receive.try_recv().unwrap().unwrap_err().contains("lost"));
    dispatch(
        Err(notify::Error::generic(&"é".repeat(2000))),
        &targets,
        &callback,
    );
    let message = receive.try_recv().unwrap().unwrap_err();
    assert!(message.len() <= MAX_ERROR_BYTES);
    assert!(message.contains("lost"));
}

#[test]
fn directory_content_changes_are_ignored_but_files_and_parent_replacements_wake() {
    use notify::event::{CreateKind, DataChange, RemoveKind, RenameMode};
    let root = crate::test_directory();
    let missing_parent = root.path().join("generated");
    let file = missing_parent.join("selected.png");
    let (filter, _) =
        configuration(&[root.path().into(), missing_parent.clone(), file.clone()]).unwrap();
    let targets = filter;
    let (send, receive) = mpsc::channel();
    let callback: Changed = Arc::new(move |change| {
        send.send(change).unwrap();
    });
    let content_changes = [
        ModifyKind::Any,
        ModifyKind::Data(DataChange::Any),
        ModifyKind::Metadata(MetadataKind::WriteTime),
    ];
    for kind in content_changes {
        for parent in [root.path(), missing_parent.as_path()] {
            dispatch(
                Ok(Event::new(EventKind::Modify(kind)).add_path(parent.into())),
                &targets,
                &callback,
            );
            assert!(
                receive.try_recv().is_err(),
                "directory modification must not wake: {kind:?}"
            );
        }
        dispatch(
            Ok(Event::new(EventKind::Modify(kind)).add_path(file.clone())),
            &targets,
            &callback,
        );
        assert!(
            receive.try_recv().unwrap().is_ok(),
            "selected file modification must wake: {kind:?}"
        );
    }
    for kind in [
        EventKind::Create(CreateKind::Folder),
        EventKind::Remove(RemoveKind::Folder),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)),
    ] {
        for parent in [root.path(), missing_parent.as_path()] {
            dispatch(
                Ok(Event::new(kind).add_path(parent.into())),
                &targets,
                &callback,
            );
            assert!(
                receive.try_recv().unwrap().is_ok(),
                "parent replacement must wake: {kind:?}"
            );
        }
    }
}

#[cfg(windows)]
#[test]
fn windows_native_and_canonical_prefixes_and_case_compare_equally() {
    assert_eq!(
        comparison_path(Path::new(r"C:\Artwork\Selected.PNG")),
        comparison_path(Path::new(r"\\?\c:\artwork\selected.png"))
    );
    assert_eq!(
        comparison_path(Path::new(r"\\server\Share\Selected.PNG")),
        comparison_path(Path::new(r"\\?\UNC\SERVER\share\selected.png"))
    );
}

#[test]
fn child_filter_wakes_for_matching_directories_without_recursive_noise() {
    let directory = crate::test_directory();
    let root = directory.path();
    let (send, receive) = mpsc::channel();
    let observed_root = comparison_path(root);
    let mut watch = Watch::new(Arc::new(move |change| {
        // FSEvents can deliver creation of this freshly made root after watch
        // registration. Root/ancestor topology hints must reach the production
        // worker to rebaseline, but are not evidence of child-filter noise.
        // Ignore only those hints here; mixed events, descendants and errors
        // still reach every assertion below.
        if change.as_ref().is_ok_and(|event| {
            matches!(event.kind, EventKind::Create(_) | EventKind::Remove(_)
                | EventKind::Modify(ModifyKind::Name(_)))
                && !event.paths.is_empty()
                && event.paths.iter().all(|path| observed_root.starts_with(comparison_path(path)))
        }) {
            return;
        }
        let _ = send.send(change);
    })).unwrap();
    watch.replace_with_children(&[root.to_path_buf()], Some((root, |kind, name| {
        matches!(kind, EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_)))
            && name.to_str().is_some_and(|name| name.starts_with("dcs.") || name.starts_with("DCS."))
    }))).unwrap();
    // Reproduce macOS's delayed registration hint on every test platform.
    (watch.changed)(Ok(Event::new(EventKind::Create(notify::event::CreateKind::Folder))
        .add_path(root.to_path_buf())));

    let unrelated = root.join("Other Game");
    fs::create_dir(&unrelated).unwrap();
    fs::create_dir(unrelated.join("DCS.nested")).unwrap();
    quiet(&receive);

    let profile = root.join("DCS.fixture");
    fs::create_dir(&profile).unwrap();
    let event = receive.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    assert!(event.paths.iter().any(|path| comparison_path(path) == comparison_path(&profile)), "{event:?}");
    assert!(fs::read_dir(root).unwrap().any(|entry| entry.unwrap().path() == profile));
    settled(&receive);
    fs::write(profile.join("unrelated.txt"), b"not recursive").unwrap();
    quiet(&receive);
    fs::remove_file(profile.join("unrelated.txt")).unwrap();
    fs::remove_dir(&profile).unwrap();
    let event = receive.recv_timeout(Duration::from_secs(5)).unwrap().unwrap();
    // FSEvents can coalesce lifecycle flags into a Create hint even after
    // removal. The worker rescans filesystem state after an exact-path wake.
    assert!(event.paths.iter().any(|path| comparison_path(path) == comparison_path(&profile)), "{event:?}");
    assert!(!fs::read_dir(root).unwrap().any(|entry| entry.unwrap().path() == profile));
}

#[test]
fn child_watch_rearms_when_its_missing_root_is_created_or_replaced() {
    let directory = crate::test_directory();
    let root = directory.path().join("Saved Games");
    let paths = std::slice::from_ref(&root);
    let filter: ChildFilter = |_, name| name.to_str().is_some_and(|name| name.eq_ignore_ascii_case("DCS.fixture"));
    let children = Some((root.as_path(), filter));
    let (mut watch, receive) = watched(paths);
    assert!(watch.replace_with_children(&[], children).is_err());
    watch.replace_with_children(paths, children).unwrap();

    for _ in 0..2 {
        fs::create_dir(&root).unwrap();
        changed(&receive);
        watch.replace_with_children(paths, children).unwrap();
        settled(&receive);
        fs::create_dir(root.join("DCS.fixture")).unwrap();
        changed(&receive);
        settled(&receive);
        fs::remove_dir(root.join("DCS.fixture")).unwrap();
        changed(&receive);
        settled(&receive);
        fs::remove_dir(&root).unwrap();
        changed(&receive);
        watch.replace_with_children(paths, children).unwrap();
        settled(&receive);
    }
}

#[test]
fn file_child_filter_wakes_for_in_place_writes() {
    let directory = crate::test_directory();
    let root = directory.path();
    let module = root.join("Module.json");
    fs::write(&module, "{}").unwrap();
    let (mut watch, receive) = watched(&[root.to_path_buf()]);
    watch.replace_with_children(&[root.to_path_buf()], Some((root, |_, name| {
        Path::new(name).extension().is_some_and(|extension| extension == "json")
    }))).unwrap();
    fs::write(root.join("notes.txt"), "unrelated").unwrap();
    quiet(&receive);
    fs::write(module, r#"{"module":"changed"}"#).unwrap();
    changed(&receive);
}

#[path = "watch_tree_tests.rs"]
mod tree;

#[test]
fn replacement_retires_callbacks_even_when_native_shutdown_is_delayed() {
    use notify::event::CreateKind;
    fn observe_retiring_callbacks(watch: &Watch) -> Receiver<Result<Event, String>> {
        let (send, receive) = mpsc::channel();
        *watch.watcher.changed.lock().unwrap() = Some(Arc::new(move |change| {
            let _ = send.send(change);
        }));
        receive
    }

    let directory = crate::test_directory();
    let old = directory.path().join("old.png");
    let new = directory.path().join("new.png");
    let (mut watch, receive) = watched(std::slice::from_ref(&old));
    let retired = watch.watcher.changed.clone();
    let retired_events = observe_retiring_callbacks(&watch);
    let (old_targets, _) = configuration(std::slice::from_ref(&old)).unwrap();
    watch.replace(std::slice::from_ref(&new)).unwrap();
    // Retirement waits for publishing callbacks, so these were all delivered
    // before replacement. Observe the retired gate separately from the active
    // native watcher: macOS may legitimately report parent topology events.
    retired_events.try_iter().for_each(drop);
    let (new_targets, _) = configuration(std::slice::from_ref(&new)).unwrap();
    dispatch_current(
        Ok(Event::new(EventKind::Create(CreateKind::Folder))
            .add_path(directory.path().to_path_buf())),
        &new_targets,
        &watch.watcher.changed,
    );
    // Native shutdown can be asynchronous. Inject both old data and an error
    // after replacement, without relying on when its native thread exits.
    dispatch_current(
        Ok(Event::new(EventKind::Create(CreateKind::File)).add_path(old)),
        &old_targets,
        &retired,
    );
    dispatch_current(
        Err(notify::Error::generic("retired watch error")),
        &old_targets,
        &retired,
    );
    assert!(retired_events.try_recv().is_err());
    fs::write(&new, b"active replacement").unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let event = receive
            .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
            .expect("active replacement file event")
            .unwrap();
        if event
            .paths
            .iter()
            .any(|path| comparison_path(path) == comparison_path(&new))
        {
            break;
        }
        // Parent topology hints are allowed, but cannot prove the new file is
        // watched. Other native events and errors must still fail this check.
        assert!(
            event
                .paths
                .iter()
                .all(|path| comparison_path(&new).starts_with(comparison_path(path))),
            "unexpected active watcher event: {event:?}"
        );
    }
    let retired = watch.watcher.changed.clone();
    let retired_events = observe_retiring_callbacks(&watch);
    watch.replace(&[]).unwrap();
    retired_events.try_iter().for_each(drop);
    dispatch_current(
        Ok(Event::new(EventKind::Create(CreateKind::File)).add_path(new)),
        &new_targets,
        &retired,
    );
    dispatch_current(
        Err(notify::Error::generic("emptied watch error")),
        &new_targets,
        &retired,
    );
    assert!(retired_events.try_recv().is_err());
}
