use serde_json::{json, Value};
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use {serde::Serialize, sha2::{Digest, Sha256}};

pub(super) const SUPPORTED: bool = cfg!(any(windows, target_os = "linux", target_os = "macos"));

pub(crate) fn valid_registration_hash(hash: &str) -> bool {
    hash.strip_prefix("sha256:").is_some_and(|digest| {
        digest.len() == 64 && digest.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ChangeError {
    Unsupported,
    Unavailable,
    Unauthorized,
    Conflict,
    Denied,
    Uncertain,
}

impl ChangeError {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported_platform",
            Self::Unavailable => "registration_unavailable",
            Self::Unauthorized => "access_denied",
            Self::Conflict => "registration_conflict",
            Self::Denied => "permission_denied",
            Self::Uncertain => "reconciliation_required",
        }
    }

    pub(crate) fn message(&self) -> &'static str {
        match self {
            Self::Unsupported => "Auto-start is unavailable on this platform.",
            Self::Unavailable => "The current Cockpit auto-start registration could not be read.",
            Self::Unauthorized => "The requester is no longer authorized to change auto-start.",
            Self::Conflict => "The auto-start registration changed. Review the current setting and try again.",
            Self::Denied => "The operating system denied access to the Cockpit auto-start registration.",
            Self::Uncertain => "Cockpit could not confirm the requested auto-start registration. Read the current setting before trying again.",
        }
    }
}

pub(super) fn status(registration: Option<(bool, String)>) -> Value {
    if let Some((enabled, hash)) = registration {
        return json!({"supported":SUPPORTED,"enabled":enabled,"registrationHash":hash,"error":null});
    }
    let error = if SUPPORTED { ChangeError::Unavailable } else { ChangeError::Unsupported };
    json!({"supported":SUPPORTED,"enabled":null,"registrationHash":null,
        "error":{"code":error.code(),"message":error.message()}})
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Snapshot {
    pub(super) enabled: bool,
    pub(super) hash: String,
    pub(super) installed: bool,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) enum WriteError {
    Denied,
    Other,
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn commit(
    before: &Snapshot,
    expected: &str,
    enabled: bool,
    write: impl FnOnce() -> Result<(), WriteError>,
    read: impl FnOnce() -> Result<Snapshot, String>,
) -> Result<Snapshot, ChangeError> {
    if before.hash != expected {
        return Err(ChangeError::Conflict);
    }
    let written = write();
    let after = read().map_err(|_| ChangeError::Uncertain)?;
    match written {
        Ok(()) if after.enabled == enabled && after.installed == enabled => Ok(after),
        Err(WriteError::Denied) if after == *before => Err(ChangeError::Denied),
        _ => Err(ChangeError::Uncertain),
    }
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn stable_registration<T: Eq + Serialize>(
    name: &str,
    executable: &[u8],
    mut read_records: impl FnMut() -> Result<T, String>,
    mut read_enabled: impl FnMut() -> Result<bool, String>,
    installed: impl Fn(&T) -> bool,
) -> Result<Snapshot, String> {
    for _ in 0..3 {
        let before = read_records()?;
        let enabled = read_enabled()?;
        if before == read_records()? {
            let bytes = serde_json::to_vec(&(name, executable, enabled, &before))
                .map_err(|error| error.to_string())?;
            let hash = format!("sha256:{:x}", Sha256::digest(bytes));
            return Ok(Snapshot { enabled, hash, installed: installed(&before) });
        }
    }
    Err("The auto-start registration changed repeatedly while reading.".into())
}

#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn registration_hash_changes_with_exact_record_or_executable() {
        let read = |record, executable| stable_registration("Cockpit", executable, || Ok(record), || Ok(true), |_| true).unwrap();
        let original = read(b"command A", b"/cockpit".as_slice());
        assert_eq!(original, read(b"command A", b"/cockpit"));
        assert_ne!(original, read(b"command B", b"/cockpit"));
        assert_ne!(original, read(b"command A", b"/new-cockpit"));
        assert_eq!(original.hash.len(), 71);
        assert_eq!(status(Some((original.enabled, original.hash.clone()))), json!({
            "supported":true,"enabled":true,"registrationHash":original.hash,"error":null
        }));
    }

    #[test]
    fn registration_read_retries_changed_records_and_fails_closed() {
        let mut values = [1, 2, 2, 2].into_iter();
        let reconciled = stable_registration("Cockpit", b"/cockpit", || Ok(values.next().unwrap()), || Ok(false), |_| false).unwrap();
        assert_eq!(reconciled, stable_registration("Cockpit", b"/cockpit", || Ok(2), || Ok(false), |_| false).unwrap());
        let mut value = 0;
        assert!(stable_registration("Cockpit", b"/cockpit", || { value += 1; Ok(value) }, || Ok(true), |_| false).is_err());
        assert!(stable_registration("Cockpit", b"/cockpit", || Ok(1), || Err("blocked".into()), |_| false).is_err());
    }

    #[test]
    fn stale_write_never_touches_the_os_and_disable_requires_actual_removal() {
        let before = Snapshot { enabled: false, hash: "before".into(), installed: true };
        assert_eq!(commit(&before, "stale", false, || panic!("must never write"), || panic!("no readback needed")), Err(ChangeError::Conflict));
        let read_retained = || Ok(Snapshot { enabled: false, hash: "before".into(), installed: true });
        assert_eq!(commit(&before, "before", false, || Ok(()), read_retained), Err(ChangeError::Uncertain));
        assert_eq!(commit(&before, "before", false, || Err(WriteError::Denied), read_retained), Err(ChangeError::Denied));
        let read_removed = || Ok(Snapshot { enabled: false, hash: "after".into(), installed: false });
        assert_eq!(commit(&before, "before", false, || Err(WriteError::Denied), read_removed), Err(ChangeError::Uncertain));
        assert_eq!(commit(&before, "before", false, || Err(WriteError::Other), read_removed), Err(ChangeError::Uncertain));
        assert_eq!(commit(&before, "before", false, || Ok(()), read_removed).unwrap().hash, "after");
    }
}
