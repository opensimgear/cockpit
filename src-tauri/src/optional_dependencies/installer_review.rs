use super::{catalog, installed, json, Digest, Sha256, Value};

fn fingerprint(value: &Value) -> String {
    format!("sha256:{:x}", Sha256::digest(serde_json::to_vec(value).expect("JSON value serializes")))
}

pub(crate) fn installer_review(native: bool) -> Value {
    let drivers = if native { installed::inspect() } else { installed::unsupported() };
    review(&drivers)
}

fn review(drivers: &Value) -> Value {
    let dependencies: Vec<_> = catalog().into_iter().map(|package| {
        let state = &drivers[package["id"].as_str().expect("bundled dependency ID")];
        json!({
            "id": package["id"], "name": package["name"], "version": package["version"],
            "size": package["size"], "sha256": package["sha256"],
            "expectedManifestHash": fingerprint(&package),
            "installed": state["installed"], "installedVersion": state["version"],
            "inspectionError": state["error"],
        })
    }).collect();
    json!({"supported":drivers["supported"], "dependencies":dependencies,
        "expectedSystemRevision":fingerprint(drivers)})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_review_combines_pinned_packages_and_exact_observed_driver_state() {
        let absent = installer_review(false);
        assert_eq!(absent["supported"], false);
        assert_eq!(absent["dependencies"].as_array().unwrap().len(), 2);
        assert_eq!(absent, installer_review(false));

        let mut drivers = installed::unsupported();
        drivers["supported"] = json!(true);
        drivers["vjoy"] = json!({"installed":true, "version":"different", "error":null});
        let snapshot = review(&drivers);
        let vjoy = &snapshot["dependencies"][0];
        assert_eq!(vjoy["installed"], true);
        assert_eq!(vjoy["installedVersion"], "different");
        assert_eq!(vjoy["expectedManifestHash"], absent["dependencies"][0]["expectedManifestHash"]);
        assert_ne!(vjoy["expectedManifestHash"], snapshot["dependencies"][1]["expectedManifestHash"]);
        assert!(vjoy.get("filename").is_none());
        assert!(vjoy.get("url").is_none());
        drivers["vjoy"]["version"] = json!("changed");
        assert_ne!(snapshot["expectedSystemRevision"], review(&drivers)["expectedSystemRevision"]);
    }
}
