use serde_json::{json, Value};
#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
use {serde::Serialize, sha2::{Digest, Sha256}};

const SUPPORTED: bool = cfg!(any(windows, target_os = "linux", target_os = "macos"));

pub(super) fn status(registration: Option<(bool, String)>) -> Value {
    if let Some((enabled, hash)) = registration {
        return json!({"supported":SUPPORTED,"enabled":enabled,"registrationHash":hash,"error":null});
    }
    let (code, message) = if SUPPORTED {
        ("registration_unavailable", "The current Cockpit auto-start registration could not be read.")
    } else {
        ("unsupported_platform", "Auto-start is unavailable on this platform.")
    };
    json!({"supported":SUPPORTED,"enabled":null,"registrationHash":null,
        "error":{"code":code,"message":message}})
}

#[cfg(any(windows, target_os = "linux", target_os = "macos"))]
pub(super) fn stable_registration<T: Eq + Serialize>(
    name: &str,
    executable: &[u8],
    mut read_records: impl FnMut() -> Result<T, String>,
    mut read_enabled: impl FnMut() -> Result<bool, String>,
) -> Result<(bool, String), String> {
    for _ in 0..3 {
        let before = read_records()?;
        let enabled = read_enabled()?;
        if before == read_records()? {
            let bytes = serde_json::to_vec(&(name, executable, enabled, before))
                .map_err(|error| error.to_string())?;
            return Ok((enabled, format!("sha256:{:x}", Sha256::digest(bytes))));
        }
    }
    Err("The auto-start registration changed repeatedly while reading.".into())
}

#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    #[test]
    fn registration_hash_changes_with_exact_record_or_executable() {
        let read = |record, executable| stable_registration("Cockpit", executable, || Ok(record), || Ok(true)).unwrap();
        let original = read(b"command A", b"/cockpit".as_slice());
        assert_eq!(original, read(b"command A", b"/cockpit"));
        assert_ne!(original, read(b"command B", b"/cockpit"));
        assert_ne!(original, read(b"command A", b"/new-cockpit"));
        assert_eq!(original.1.len(), 71);
        assert_eq!(status(Some(original.clone())), json!({
            "supported":true,"enabled":true,"registrationHash":original.1,"error":null
        }));
    }

    #[test]
    fn registration_read_retries_changed_records_and_fails_closed() {
        let mut values = [1, 2, 2, 2].into_iter();
        let reconciled = stable_registration("Cockpit", b"/cockpit", || Ok(values.next().unwrap()), || Ok(false)).unwrap();
        assert_eq!(reconciled, stable_registration("Cockpit", b"/cockpit", || Ok(2), || Ok(false)).unwrap());
        let mut value = 0;
        assert!(stable_registration("Cockpit", b"/cockpit", || { value += 1; Ok(value) }, || Ok(true)).is_err());
        assert!(stable_registration("Cockpit", b"/cockpit", || Ok(1), || Err("blocked".into())).is_err());
    }
}
