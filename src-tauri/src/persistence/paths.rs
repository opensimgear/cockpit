//! Resolve all native application roots to one SQLite authority before workers start.
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};
type Environment<'a> = &'a dyn Fn(&str) -> Option<OsString>;
const PORTABLE_MARKER: &str = "cockpit.portable";
fn has_portable_marker(root: &Path) -> bool {
    root.join(PORTABLE_MARKER).is_file()
}

pub(crate) fn is_portable() -> bool {
    std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(Path::parent)
        .is_some_and(has_portable_marker)
}

fn system_environment(name: &str) -> Option<OsString> {
    std::env::var_os(name)
}
pub fn database_path() -> Result<PathBuf, String> {
    let anchor = try_config_path()?;
    Ok(database_path_in(&system_environment, &anchor))
}
pub fn config_path() -> PathBuf {
    try_config_path().expect("Cannot resolve the Cockpit configuration namespace")
}
pub(crate) fn try_config_path() -> Result<PathBuf, String> {
    config_path_in(
        &system_environment,
        std::env::current_exe().ok().as_deref(),
        cfg!(debug_assertions),
    )
}
pub(crate) fn initialize(
    additional_roots: &[PathBuf],
    database: &osg_persistence::Database,
) -> Result<(), String> {
    initialize_in(
        additional_roots,
        &system_environment,
        std::env::current_exe().ok().as_deref(),
        cfg!(debug_assertions),
        database,
    )
}
fn database_path_in(environment: Environment<'_>, anchor: &std::path::Path) -> PathBuf {
    environment("OSG_SQLITE_DATABASE")
        .map(PathBuf::from)
        .unwrap_or_else(|| anchor.with_file_name("cockpit.sqlite3"))
}
fn initialize_in(
    additional_roots: &[PathBuf],
    environment: Environment<'_>,
    executable: Option<&Path>,
    development: bool,
    database: &osg_persistence::Database,
) -> Result<(), String> {
    let anchor = config_path_in(environment, executable, development)?;
    let mut roots = vec![anchor
        .parent()
        .ok_or("Invalid configuration namespace.")?
        .to_path_buf()];
    if let Some(games) = environment("OSG_GAMES_CONFIG") {
        let path = PathBuf::from(games);
        roots.push(
            path.parent()
                .ok_or("Invalid games namespace.")?
                .to_path_buf(),
        );
    }
    roots.extend_from_slice(additional_roots);
    if database.path() != database_path_in(environment, &anchor) {
        return Err(
            "The opened database does not match the configured persistence namespace.".into(),
        );
    }
    osg_persistence::register_database_namespace(&roots, database)
}
fn config_path_in(
    environment: Environment<'_>,
    executable: Option<&Path>,
    development: bool,
) -> Result<PathBuf, String> {
    if let Some(path) = environment("OSG_DCS_BIOS_CONFIG") {
        return Ok(PathBuf::from(path));
    }
    let executable_root = executable
        .and_then(Path::parent)
        .filter(|root| root.is_absolute());
    if development {
        return executable_root.map(|root| root.join("dcs-bios.json"))
            .ok_or_else(|| "Cannot determine the development executable directory; refusing to use installed Cockpit data.".into());
    }
    // Release binaries use local data only with the adjacent portable marker.
    // Installed releases retain their platform data directory; cwd is ignored.
    if let Some(root) = executable_root.filter(|root| has_portable_marker(root)) {
        return Ok(root.join("dcs-bios.json"));
    }
    let home = environment("HOME").map(PathBuf::from).unwrap_or_default();
    #[cfg(target_os = "macos")]
    let root = home.join("Library/Application Support/org.opensimgear.cockpit");
    #[cfg(target_os = "windows")]
    let root = environment("APPDATA")
        .map(PathBuf::from)
        .unwrap_or(home)
        .join("OpenSimGear/Cockpit");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let root = environment("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join(".config"))
        .join("opensimgear/cockpit");
    Ok(root.join("dcs-bios.json"))
}
#[cfg(test)]
#[path = "path_tests.rs"]
mod tests;
