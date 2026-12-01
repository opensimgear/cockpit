use super::*;

const MAX_UTILITY_BYTES: u64 = 128 * 1024 * 1024;

fn configuration_app(id: &str) -> Result<ConfigurationApp, String> {
    match id {
        "vjoy" => Ok(ConfigurationApp::VJoy),
        "hidhide" => Ok(ConfigurationApp::HidHide),
        _ => Err("Choose the vjoy or hidhide configuration utility.".into()),
    }
}

fn installed_path(app: ConfigurationApp) -> Result<std::path::PathBuf, String> {
    if !cfg!(windows) {
        return Err("Configuration tools are available in the Windows desktop app.".into());
    }
    let root = std::env::var_os("ProgramW6432")
        .or_else(|| std::env::var_os("ProgramFiles"))
        .ok_or("Windows Program Files directory is unavailable.")?;
    Ok(configuration_path(Path::new(&root), app))
}

// Keep this handle alive until the trusted launcher has handed the exact file
// to Windows. FILE_SHARE_READ denies both writes and replacement during UAC.
fn fingerprint(path: &Path) -> Result<(File, String), String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1);
    }
    let file = options.open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() {
        return Err("The installed configuration utility is not a regular file.".into());
    }
    if metadata.len() > MAX_UTILITY_BYTES {
        return Err("The installed configuration utility exceeds the 128 MiB inspection limit.".into());
    }
    let mut digest = Sha256::new();
    let mut buffer = [0u8; 65536];
    let mut reader = (&file).take(MAX_UTILITY_BYTES + 1);
    let mut bytes = 0;
    loop {
        let count = reader.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 { break; }
        bytes += count as u64;
        if bytes > MAX_UTILITY_BYTES {
            return Err("The installed configuration utility exceeds the 128 MiB inspection limit.".into());
        }
        digest.update(&buffer[..count]);
    }
    Ok((file, format!("sha256:{:x}", digest.finalize())))
}

pub(crate) fn configuration_evidence(id: &str) -> Result<Value, String> {
    let app = configuration_app(id)?;
    let evidence = installed_path(app).and_then(|path| {
        fingerprint(&path).map(|(_, hash)| hash).map_err(|error| {
            format!("{} Could not inspect the installed utility: {error}", app.missing_message())
        })
    });
    let (hash, reason) = match evidence {
        Ok(hash) => (Some(hash), None),
        Err(reason) => (None, Some(reason)),
    };
    Ok(json!({"id":id,"name":app.label(),"expectedUtilityHash":hash,
        "eligible":reason.is_none(),"blockedReason":reason}))
}

fn verify_reviewed(path: &Path, expected_hash: &str) -> Result<File, String> {
    if expected_hash.len() != 71 || !expected_hash.starts_with("sha256:")
        || !expected_hash[7..].bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("Provide the exact observed configuration utility hash.".into());
    }
    let (verified, hash) = fingerprint(path)
        .map_err(|error| format!("The configuration utility is unavailable: {error}"))?;
    if hash != expected_hash {
        return Err("Configuration utility hash conflict: the installed executable changed; inspect it again.".into());
    }
    Ok(verified)
}

pub(crate) fn launch_reviewed_configuration(id: &str, expected_hash: &str) -> Result<&'static str, String> {
    let app = configuration_app(id)?;
    let path = installed_path(app)?;
    let _verified = verify_reviewed(&path, expected_hash)?;
    #[cfg(windows)]
    {
        match launch_configuration_path(app, &path) {
            Ok(()) => Ok("launched"),
            Err(message) if message.contains("was cancelled.") => Ok("cancelled"),
            Err(message) => Err(message),
        }
    }
    #[cfg(not(windows))]
    Err("Configuration tools are available in the Windows desktop app.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utility_identity_and_hash_are_exact_and_never_accept_paths() {
        assert!(configuration_app("../tool.exe").is_err());
        assert!(configuration_app("VJoy").is_err());
        assert_eq!(configuration_app("vjoy").unwrap(), ConfigurationApp::VJoy);
        assert_eq!(configuration_app("hidhide").unwrap(), ConfigurationApp::HidHide);
        let directory = crate::test_directory();
        let path = directory.path().join("utility.exe");
        std::fs::write(&path, b"abc").unwrap();
        let (_, hash) = fingerprint(&path).unwrap();
        assert_eq!(hash, "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        drop(verify_reviewed(&path, &hash).unwrap());
        assert!(verify_reviewed(&path, "invalid").unwrap_err().contains("exact observed"));
        std::fs::write(&path, b"modified").unwrap();
        assert_ne!(fingerprint(&path).unwrap().1, hash);
        assert!(verify_reviewed(&path, &hash).unwrap_err().contains("hash conflict"));
        assert!(fingerprint(directory.path()).is_err());
        assert!(fingerprint(&directory.path().join("missing.exe")).is_err());
        let oversized = File::create(directory.path().join("oversized.exe")).unwrap();
        oversized.set_len(MAX_UTILITY_BYTES + 1).unwrap();
        drop(oversized);
        assert!(fingerprint(&directory.path().join("oversized.exe")).unwrap_err().contains("128 MiB"));
    }

    #[cfg(windows)]
    #[test]
    fn verified_utility_handle_denies_writes_and_replacement_until_handoff_finishes() {
        let directory = crate::test_directory();
        let path = directory.path().join("utility.exe");
        std::fs::write(&path, b"safe test bytes, never executed").unwrap();
        let (guard, _) = fingerprint(&path).unwrap();
        assert!(std::fs::write(&path, b"replaced").is_err());
        assert!(std::fs::remove_file(&path).is_err());
        drop(guard);
        std::fs::write(&path, b"replaced").unwrap();
    }
}
