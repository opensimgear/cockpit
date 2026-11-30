use super::*;
use std::collections::BTreeMap;

fn release_config_path(environment: Environment<'_>, executable: Option<&Path>) -> PathBuf {
    super::config_path_in(environment, executable, false).unwrap()
}
fn initialize_release(
    roots: &[PathBuf],
    environment: Environment<'_>,
    executable: Option<&Path>,
    database: &osg_persistence::Database,
) -> Result<(), String> {
    super::initialize_in(roots, environment, executable, false, database)
}

#[test]
fn unmarked_development_entry_points_use_their_own_executable_directory() {
    let dir = crate::test_directory();
    let installed = dir.path().join("installed");
    let environment = |name: &str| {
        matches!(name, "HOME" | "APPDATA" | "XDG_CONFIG_HOME")
            .then(|| installed.clone().into_os_string())
    };
    for (name, folder) in [
        ("osg-cockpit.exe", "checkout-a/target/debug"),
        ("osg-gateway-service.exe", "checkout-b/target/debug"),
    ] {
        let root = dir.path().join(folder);
        let executable = root.join(name);
        let anchor = super::config_path_in(&environment, Some(&executable), true).unwrap();
        assert_eq!(anchor, root.join("dcs-bios.json"));
        assert_eq!(
            database_path_in(&environment, &anchor),
            root.join("cockpit.sqlite3")
        );
        assert_ne!(anchor, release_config_path(&environment, Some(&executable)));
    }
    assert!(!installed.exists());
}

#[test]
fn development_executable_lookup_failure_is_closed_unless_namespace_is_explicit() {
    let dir = crate::test_directory();
    let installed = dir.path().join("installed");
    let environment = |name: &str| {
        matches!(name, "HOME" | "APPDATA" | "XDG_CONFIG_HOME")
            .then(|| installed.clone().into_os_string())
    };
    let private = osg_persistence::Database::open(dir.path().join("private.sqlite3")).unwrap();
    for executable in [None, Some(Path::new("relative/osg-cockpit.exe"))] {
        assert!(super::config_path_in(&environment, executable, true).is_err());
        assert!(super::initialize_in(&[], &environment, executable, true, &private).is_err());
    }
    let explicit = dir.path().join("fixture/dcs.json");
    let database = dir.path().join("fixture/isolated.sqlite3");
    let environment = |name: &str| match name {
        "OSG_DCS_BIOS_CONFIG" => Some(explicit.clone().into_os_string()),
        "OSG_SQLITE_DATABASE" => Some(database.clone().into_os_string()),
        _ => None,
    };
    let anchor = super::config_path_in(&environment, None, true).unwrap();
    assert_eq!(anchor, explicit);
    assert_eq!(database_path_in(&environment, &anchor), database);
    let configured = osg_persistence::Database::open(&database).unwrap();
    super::initialize_in(&[], &environment, None, true, &configured).unwrap();
    assert!(!installed.exists());
}
#[test]
fn platform_defaults_and_explicit_namespaces_are_resolved_without_changing_environment() {
    let dir = crate::test_directory();
    let home = dir.path().join("home");
    let settings = dir.path().join("settings");
    let mut values = BTreeMap::<&str, OsString>::from([("HOME", home.clone().into_os_string())]);
    let default = release_config_path(&|name| values.get(name).cloned(), None);
    #[cfg(windows)]
    assert_eq!(default, home.join("OpenSimGear/Cockpit/dcs-bios.json"));
    #[cfg(target_os = "macos")]
    assert_eq!(
        default,
        home.join("Library/Application Support/org.opensimgear.cockpit/dcs-bios.json")
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    assert_eq!(
        default,
        home.join(".config/opensimgear/cockpit/dcs-bios.json")
    );
    values.insert("APPDATA", settings.clone().into_os_string());
    values.insert("XDG_CONFIG_HOME", settings.clone().into_os_string());
    let configured = release_config_path(&|name| values.get(name).cloned(), None);
    #[cfg(windows)]
    assert_eq!(
        configured,
        settings.join("OpenSimGear/Cockpit/dcs-bios.json")
    );
    #[cfg(not(any(windows, target_os = "macos")))]
    assert_eq!(
        configured,
        settings.join("opensimgear/cockpit/dcs-bios.json")
    );
    let explicit = dir.path().join("isolated/dcs.json");
    values.insert("OSG_DCS_BIOS_CONFIG", explicit.clone().into_os_string());
    assert_eq!(
        release_config_path(&|name| values.get(name).cloned(), None),
        explicit
    );
    assert_eq!(
        database_path_in(&|name| values.get(name).cloned(), &explicit),
        explicit.with_file_name("cockpit.sqlite3")
    );
    assert!(!dir.path().join("home").exists());
}
#[test]
fn native_desktop_and_configured_game_roots_share_the_requested_database() {
    let dir = crate::test_directory();
    let native = dir.path().join("native/dcs.json");
    let games = dir.path().join("games/config.json");
    let desktop = dir.path().join("desktop");
    let database = dir.path().join("database/cockpit.sqlite3");
    let values = BTreeMap::<&str, OsString>::from([
        ("OSG_DCS_BIOS_CONFIG", native.clone().into_os_string()),
        ("OSG_GAMES_CONFIG", games.clone().into_os_string()),
        ("OSG_SQLITE_DATABASE", database.clone().into_os_string()),
    ]);
    let mut lease = osg_persistence::NamespaceLease::acquire(&database).unwrap();
    let initialized = lease.open_database().unwrap();
    initialize_release(
        &[desktop.clone()],
        &|name| values.get(name).cloned(),
        None,
        &initialized,
    )
    .unwrap();
    assert_eq!(initialized.path(), database);
    initialized.integrity_check().unwrap();
    for anchor in [native, games, desktop.join("preferences.json")] {
        assert_eq!(
            osg_persistence::Database::for_namespace(&anchor)
                .unwrap()
                .path(),
            database
        );
        assert!(!anchor.exists());
    }
    assert!(initialize_release(
        &[],
        &|name| (name == "OSG_DCS_BIOS_CONFIG").then(|| "relative.json".into()),
        None,
        &initialized
    )
    .is_err());
    let other = dir.path().join("other/dcs.json");
    let other_database =
        osg_persistence::Database::open(other.with_file_name("cockpit.sqlite3")).unwrap();
    initialize_release(
        &[],
        &|name| (name == "OSG_DCS_BIOS_CONFIG").then(|| other.clone().into_os_string()),
        None,
        &other_database,
    )
    .unwrap();
}

#[test]
fn only_an_adjacent_portable_marker_selects_the_executable_directory_for_both_entry_points() {
    let dir = crate::test_directory();
    let app_data = dir.path().join("installed");
    let portable = dir.path().join("portable");
    std::fs::create_dir(&portable).unwrap();
    let environment = |name: &str| {
        matches!(name, "HOME" | "APPDATA" | "XDG_CONFIG_HOME")
            .then(|| app_data.clone().into_os_string())
    };
    let installed = release_config_path(&environment, None);
    let marker = portable.join("cockpit.portable");
    std::fs::create_dir(&marker).unwrap();
    for entry in ["osg-cockpit.exe", "osg-gateway-service.exe"] {
        let executable = portable.join(entry);
        assert_eq!(
            release_config_path(&environment, Some(&executable)),
            installed,
            "A directory named like the marker is not a portable marker"
        );
    }
    std::fs::remove_dir(&marker).unwrap();
    std::fs::write(&marker, "").unwrap();
    for entry in ["osg-cockpit.exe", "osg-gateway-service.exe"] {
        let executable = portable.join(entry);
        let anchor = release_config_path(&environment, Some(&executable));
        assert_eq!(anchor, portable.join("dcs-bios.json"));
        assert_eq!(
            database_path_in(&environment, &anchor),
            portable.join("cockpit.sqlite3")
        );
    }
    let unmarked = dir.path().join("unmarked/osg-cockpit.exe");
    assert_eq!(
        release_config_path(&environment, Some(&unmarked)),
        installed
    );
    assert!(
        !app_data.exists(),
        "Selection must not create or migrate installed data"
    );
}

#[test]
fn portable_and_installed_namespaces_keep_distinct_databases_and_explicit_overrides_win() {
    let dir = crate::test_directory();
    let portable = dir.path().join("portable");
    let installed_home = dir.path().join("installed");
    std::fs::create_dir(&portable).unwrap();
    std::fs::write(portable.join("cockpit.portable"), "").unwrap();
    let executable = portable.join("osg-cockpit.exe");
    let mut values = BTreeMap::<&str, OsString>::from([
        ("HOME", installed_home.clone().into_os_string()),
        ("APPDATA", installed_home.clone().into_os_string()),
        ("XDG_CONFIG_HOME", installed_home.clone().into_os_string()),
    ]);
    let anchor = release_config_path(&|name| values.get(name).cloned(), Some(&executable));
    let portable_database =
        osg_persistence::Database::open(database_path_in(&|_| None, &anchor)).unwrap();
    initialize_release(
        &[],
        &|name| values.get(name).cloned(),
        Some(&executable),
        &portable_database,
    )
    .unwrap();
    let installed = release_config_path(&|name| values.get(name).cloned(), None);
    let installed_database =
        osg_persistence::Database::open(database_path_in(&|_| None, &installed)).unwrap();
    initialize_release(
        &[],
        &|name| values.get(name).cloned(),
        None,
        &installed_database,
    )
    .unwrap();
    for (database, value) in [
        (&portable_database, b"portable".as_slice()),
        (&installed_database, b"installed".as_slice()),
    ] {
        database
            .commit(&[osg_persistence::Change {
                domain: "settings",
                key: "isolation",
                expected_revision: 0,
                payload: Some(value),
            }])
            .unwrap();
    }
    for (namespace, expected, value) in [
        (&anchor, portable_database.path(), b"portable".as_slice()),
        (
            &installed,
            installed_database.path(),
            b"installed".as_slice(),
        ),
    ] {
        let database = osg_persistence::Database::for_namespace(namespace).unwrap();
        assert_eq!(database.path(), expected);
        assert_eq!(
            database
                .read("settings", "isolation")
                .unwrap()
                .unwrap()
                .payload,
            value
        );
    }
    assert_ne!(portable_database.path(), installed_database.path());
    let explicit = dir.path().join("explicit/dcs.json");
    let database = dir.path().join("explicit/database.sqlite3");
    values.insert("OSG_SQLITE_DATABASE", database.clone().into_os_string());
    assert_eq!(
        release_config_path(&|name| values.get(name).cloned(), Some(&executable)),
        anchor
    );
    assert_eq!(
        database_path_in(&|name| values.get(name).cloned(), &anchor),
        database
    );
    values.insert("OSG_DCS_BIOS_CONFIG", explicit.clone().into_os_string());
    assert_eq!(
        release_config_path(&|name| values.get(name).cloned(), Some(&executable)),
        explicit
    );
    assert_eq!(
        database_path_in(&|name| values.get(name).cloned(), &explicit),
        database
    );
}

#[test]
fn actual_dev_and_portable_entry_points_do_not_touch_installed_data() {
    const CHILD: &str = "OSG_TEST_PORTABLE_PATH_PROCESS";
    if std::env::var_os(CHILD).is_some() {
        let executable = std::env::current_exe().unwrap();
        let root = executable.parent().unwrap();
        assert_eq!(config_path(), root.join("dcs-bios.json"));
        assert_eq!(database_path().unwrap(), root.join("cockpit.sqlite3"));
        let mut lease =
            osg_persistence::NamespaceLease::acquire(&database_path().unwrap()).unwrap();
        let database = lease.open_database().unwrap();
        initialize(&[], &database).unwrap();
        let profile = root.join("profiles-v2/fixture.json");
        assert_eq!(
            osg_persistence::Database::for_namespace(&profile)
                .unwrap()
                .path(),
            database.path()
        );
        database.integrity_check().unwrap();
        return;
    }
    let dir = crate::test_directory();
    let portable = dir.path().join("portable");
    let installed = dir.path().join("installed");
    std::fs::create_dir(&portable).unwrap();
    // Both binaries share these entry points. Use the service layout here so
    // current_exe, rather than cwd or a mocked path, determines the namespace.
    let executable = portable.join(format!(
        "osg-gateway-service{}",
        std::env::consts::EXE_SUFFIX
    ));
    std::fs::copy(std::env::current_exe().unwrap(), &executable).unwrap();
    for marked in [false, true] {
        if !marked && !cfg!(debug_assertions) {
            continue;
        }
        if marked {
            std::fs::write(portable.join("cockpit.portable"), "").unwrap();
        }
        let output = std::process::Command::new(&executable)
        .args([
            "--exact",
            "config_paths::tests::actual_dev_and_portable_entry_points_do_not_touch_installed_data",
        ])
        .env(CHILD, "1")
        .env("HOME", &installed)
        .env("APPDATA", &installed)
        .env("XDG_CONFIG_HOME", &installed)
        .env_remove("OSG_DCS_BIOS_CONFIG")
        .env_remove("OSG_SQLITE_DATABASE")
        .env_remove("OSG_GAMES_CONFIG")
        .output()
        .unwrap();
        assert!(
            output.status.success(),
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(portable.join("cockpit.sqlite3").is_file());
        assert!(
            !installed.exists(),
            "Portable startup must not create an installed namespace"
        );
    }
}
