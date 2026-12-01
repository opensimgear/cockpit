//! Resolve only fixed standalone adapters or the exact official npm package bin.
use super::NativeProvider;
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
};

pub(super) struct Launch {
    pub(super) executable: PathBuf,
    pub(super) arguments: Vec<PathBuf>,
    stamps: Vec<PathBuf>,
}

impl Launch {
    pub(super) fn revision(&self) -> Option<u64> {
        let mut hash = DefaultHasher::new();
        for path in std::iter::once(&self.executable).chain(self.stamps.iter()) {
            let metadata = path.metadata().ok()?;
            path.hash(&mut hash);
            metadata.len().hash(&mut hash);
            metadata.modified().ok()?.hash(&mut hash);
        }
        Some((hash.finish() & ((1u64 << 53) - 1)).max(1))
    }
}

pub(super) fn installed(provider: NativeProvider) -> Option<Launch> {
    let paths = std::env::var_os("PATH")?;
    installed_in(provider, std::env::split_paths(&paths).collect())
}

fn installed_in(provider: NativeProvider, paths: Vec<PathBuf>) -> Option<Launch> {
    let paths: Vec<_> = paths
        .into_iter()
        .filter(|path| path.is_absolute())
        .collect();
    // A standalone adapter anywhere on PATH takes precedence over npm shims.
    if let Some(executable) = paths
        .iter()
        .map(|directory| directory.join(provider.executable()))
        .find(|path| path.is_file())
    {
        return Some(Launch {
            executable,
            arguments: vec![],
            stamps: vec![],
        });
    }
    let node_name = if cfg!(windows) { "node.exe" } else { "node" };
    let node = paths
        .iter()
        .map(|directory| directory.join(node_name))
        .find(|path| path.is_file())?
        .canonicalize()
        .ok()?;
    let package_name = match provider {
        NativeProvider::Claude => "claude-agent-acp",
        NativeProvider::Codex => "codex-acp",
    };
    let expected_name = format!("@agentclientprotocol/{package_name}");
    for directory in paths {
        let root = directory
            .join("node_modules/@agentclientprotocol")
            .join(package_name);
        let Some((entry, manifest)) = package_entry(&root, &expected_name, package_name) else {
            continue;
        };
        return Some(Launch {
            executable: node,
            arguments: vec![node_entry(&entry)],
            stamps: vec![entry, manifest],
        });
    }
    None
}

fn node_entry(entry: &Path) -> PathBuf {
    // Node's main-module loader cannot resolve Windows verbatim disk paths.
    // Keep the canonical path for containment and revisions and simplify only the argument.
    #[cfg(windows)]
    let entry = dunce::simplified(entry);
    entry.to_owned()
}

fn package_entry(root: &Path, expected_name: &str, command: &str) -> Option<(PathBuf, PathBuf)> {
    let root = root.canonicalize().ok()?;
    let manifest = root.join("package.json").canonicalize().ok()?;
    if !manifest.starts_with(&root) || manifest.metadata().ok()?.len() > 64 * 1024 {
        return None;
    }
    let package: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&manifest).ok()?).ok()?;
    if package["name"].as_str() != Some(expected_name) {
        return None;
    }
    let bin = package["bin"]
        .as_str()
        .or_else(|| package["bin"][command].as_str())?;
    let relative = Path::new(bin);
    if relative.is_absolute() {
        return None;
    }
    let entry = root.join(relative).canonicalize().ok()?;
    if !entry.starts_with(&root)
        || !entry.is_file()
        || !entry.extension().is_some_and(|ext| {
            ["js", "mjs", "cjs"]
                .iter()
                .any(|allowed| ext.eq_ignore_ascii_case(allowed))
        })
    {
        return None;
    }
    Some((entry, manifest))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_official_npm_entry_without_running_a_shim_and_tracks_all_launch_files() {
        let root = tempfile::tempdir().unwrap();
        let prefix = root.path();
        let package = prefix.join("node_modules/@agentclientprotocol/codex-acp");
        std::fs::create_dir_all(package.join("dist")).unwrap();
        let node = prefix.join(if cfg!(windows) { "node.exe" } else { "node" });
        std::fs::write(&node, "synthetic node, never executed").unwrap();
        std::fs::write(prefix.join("codex-acp.ps1"), "shim, never executed").unwrap();
        std::fs::write(
            package.join("package.json"),
            r#"{"name":"@agentclientprotocol/codex-acp","bin":{"codex-acp":"dist/index.js"}}"#,
        )
        .unwrap();
        let entry = package.join("dist/index.js");
        std::fs::write(&entry, "synthetic entry, never executed").unwrap();
        let launch = installed_in(NativeProvider::Codex, vec![prefix.to_owned()]).unwrap();
        assert_eq!(launch.executable, node.canonicalize().unwrap());
        assert_eq!(
            launch.arguments,
            vec![node_entry(&entry.canonicalize().unwrap())]
        );
        #[cfg(windows)]
        assert_eq!(launch.arguments, vec![entry.clone()]);
        let before = launch.revision().unwrap();
        std::fs::write(&entry, "changed synthetic entry").unwrap();
        assert_ne!(launch.revision(), Some(before));
        let before = launch.revision().unwrap();
        std::fs::write(&node, "changed synthetic node").unwrap();
        assert_ne!(launch.revision(), Some(before));
        let standalone = prefix.join(NativeProvider::Codex.executable());
        std::fs::write(&standalone, "synthetic standalone").unwrap();
        assert!(installed_in(NativeProvider::Codex, vec![prefix.to_owned()])
            .unwrap()
            .arguments
            .is_empty());
        assert!(installed_in(NativeProvider::Codex, vec![PathBuf::from("relative")]).is_none());
    }

    #[test]
    fn rejects_wrong_package_identity_escaping_entry_and_non_javascript_bins() {
        let root = tempfile::tempdir().unwrap();
        let package = root.path().join("package");
        std::fs::create_dir(&package).unwrap();
        for (name, bin) in [
            ("untrusted", "index.js"),
            ("@agentclientprotocol/codex-acp", "../outside.js"),
            ("@agentclientprotocol/codex-acp", "script.ps1"),
        ] {
            std::fs::write(
                package.join("package.json"),
                serde_json::to_vec(&serde_json::json!({"name":name,"bin":bin})).unwrap(),
            )
            .unwrap();
            std::fs::write(package.join("index.js"), "test").unwrap();
            std::fs::write(root.path().join("outside.js"), "test").unwrap();
            std::fs::write(package.join("script.ps1"), "test").unwrap();
            assert!(
                package_entry(&package, "@agentclientprotocol/codex-acp", "codex-acp").is_none()
            );
        }
    }
}
