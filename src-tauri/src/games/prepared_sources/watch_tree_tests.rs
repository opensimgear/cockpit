use super::*;

fn matching(
    receive: &Receiver<Result<Event, String>>,
    predicate: impl Fn(&Event) -> bool,
    pending: impl Fn(&Event) -> bool,
) -> Event {
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        let remaining = deadline
            .checked_duration_since(std::time::Instant::now())
            .expect("Matching native tree event did not arrive");
        let event = receive
            .recv_timeout(remaining)
            .expect("Matching native tree event")
            .unwrap();
        if predicate(&event) {
            return event;
        }
        assert!(pending(&event), "Unexpected native tree event: {event:?}");
    }
}

fn names(event: &Event, path: &Path) -> bool {
    event
        .paths
        .iter()
        .any(|candidate| comparison_path(candidate) == comparison_path(path))
}

fn topology_at(event: &Event, paths: &[&Path]) -> bool {
    matches!(
        event.kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    ) && !event.paths.is_empty()
        && event.paths.iter().all(|candidate| {
            paths
                .iter()
                .any(|path| comparison_path(candidate) == comparison_path(path))
        })
}

#[test]
fn tree_dispatch_ignores_unrelated_data_and_siblings_but_preserves_topology_hints() {
    use notify::event::{CreateKind, DataChange};
    let directory = crate::test_directory();
    let root = directory.path().join("Aircraft");
    fs::create_dir(&root).unwrap();
    let (mut targets, _) = configuration(std::slice::from_ref(&root)).unwrap();
    targets.tree = Some((comparison_path(&root), aircraft_tree_filter));
    let (send, receive) = mpsc::channel();
    let changed: Changed = Arc::new(move |change| {
        send.send(change).unwrap();
    });
    for (kind, path) in [
        (
            EventKind::Modify(ModifyKind::Data(DataChange::Content)),
            root.join("readme.txt"),
        ),
        (
            EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any)),
            root.join("readme.txt"),
        ),
        (
            EventKind::Create(CreateKind::File),
            directory.path().join("outside.acf"),
        ),
    ] {
        dispatch(Ok(Event::new(kind).add_path(path)), &targets, &changed);
        assert!(
            receive.try_recv().is_err(),
            "Unrelated event reached the tree subscriber: {kind:?}"
        );
    }
    for path in [root.clone(), root.join("Community")] {
        dispatch(
            Ok(Event::new(EventKind::Create(CreateKind::Folder)).add_path(path.clone())),
            &targets,
            &changed,
        );
        let event = receive.try_recv().unwrap().unwrap();
        assert_eq!(event.kind, EventKind::Create(CreateKind::Folder));
        assert_eq!(event.paths, vec![path]);
    }
}

fn aircraft_tree_filter(kind: EventKind, path: &Path) -> bool {
    let aircraft_file = path
        .extension()
        .and_then(std::ffi::OsStr::to_str)
        .is_some_and(|extension| extension.eq_ignore_ascii_case("acf"));
    let directory_change = matches!(
        kind,
        EventKind::Create(_) | EventKind::Remove(_) | EventKind::Modify(ModifyKind::Name(_))
    );
    aircraft_file || directory_change
}

#[test]
fn tree_watch_recovers_when_missing_aircraft_root_and_nested_directories_appear() {
    let directory = crate::test_directory();
    let root = directory.path().join("Aircraft");
    let paths = std::slice::from_ref(&root);
    let (send, receive) = mpsc::channel();
    let mut watch = Watch::new(Arc::new(move |change| {
        let _ = send.send(change);
    }))
    .unwrap();
    watch
        .replace_tree(paths, &root, aircraft_tree_filter)
        .unwrap();

    fs::create_dir(&root).unwrap();
    changed(&receive);
    watch
        .replace_tree(paths, &root, aircraft_tree_filter)
        .unwrap();
    settled(&receive);

    let nested = root.join("Community");
    fs::create_dir(&nested).unwrap();
    changed(&receive);
    watch
        .replace_tree(paths, &root, aircraft_tree_filter)
        .unwrap();
    settled(&receive);

    let aircraft = nested.join("Example.acf");
    fs::write(&aircraft, "first").unwrap();
    changed(&receive);
}

#[test]
fn tree_watch_observes_nested_directory_rename_and_new_aircraft() {
    let directory = crate::test_directory();
    let root = directory.path().join("Aircraft");
    let old = root.join("Community");
    let renamed = root.join("Community-renamed");
    fs::create_dir_all(&old).unwrap();
    fs::write(old.join("readme.txt"), "baseline").unwrap();
    let paths = std::slice::from_ref(&root);
    let (send, receive) = mpsc::channel();
    let mut watch = Watch::new(Arc::new(move |change| {
        let _ = send.send(change);
    }))
    .unwrap();
    watch
        .replace_tree(paths, &root, aircraft_tree_filter)
        .unwrap();

    // FSEvents can report setup topology after watch registration returns.
    let (mut setup, _) = configuration(paths).unwrap();
    setup.tree = Some((comparison_path(&root), aircraft_tree_filter));
    dispatch_current(
        Ok(Event::new(EventKind::Create(notify::event::CreateKind::Folder)).add_path(root.clone())),
        &setup,
        &watch.watcher.changed,
    );

    fs::write(old.join("readme.txt"), "unrelated").unwrap();
    fs::write(directory.path().join("outside.acf"), "unrelated sibling").unwrap();
    fs::rename(&old, &renamed).unwrap();
    let readme = old.join("readme.txt");
    let renamed_readme = renamed.join("readme.txt");
    let topology_paths = [
        root.as_path(),
        old.as_path(),
        renamed.as_path(),
        readme.as_path(),
        renamed_readme.as_path(),
    ];
    matching(
        &receive,
        |event| {
            // Native backends may represent a rename as remove/create.
            matches!(
                event.kind,
                EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
            ) && names(event, &renamed)
        },
        |event| topology_at(event, &topology_paths),
    );
    watch
        .replace_tree(paths, &root, aircraft_tree_filter)
        .unwrap();
    settled(&receive);

    let aircraft = renamed.join("Example.acf");
    fs::write(&aircraft, "new aircraft").unwrap();
    matching(
        &receive,
        |event| matches!(event.kind, EventKind::Create(_)) && names(event, &aircraft),
        |event| {
            topology_at(event, &topology_paths)
                || (matches!(event.kind, EventKind::Modify(_)) && names(event, &aircraft))
        },
    );
}
