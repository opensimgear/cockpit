use super::*;

impl Jobs {
    pub(crate) fn simulation_artifact(
        &self,
        owner: &str,
        id: &str,
        expected_hash: &str,
    ) -> Result<Arc<Value>, String> {
        let bytes = {
            let mut inner = self.lock();
            Self::prune(&mut inner);
            let artifact = inner
                .artifacts
                .iter()
                .find(|artifact| artifact.owner == owner && artifact.id == id)
                .ok_or("Compiled artifact is unknown, expired, or belongs to another owner.")?;
            if artifact.hash != expected_hash {
                return Err("Compiled artifact hash does not match.".into());
            }
            artifact.bytes.clone()
        };
        let mut compiled: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "The retained compiled artifact is invalid.")?;
        // The reducer needs the manifest and behavior data, never texture or audio bytes.
        let assets = compiled
            .get_mut("assets")
            .filter(|assets| assets.is_array())
            .ok_or("The retained compiled artifact has no asset bundle.")?;
        *assets = Value::Array(Vec::new());
        Ok(Arc::new(compiled))
    }
}

#[cfg(test)]
#[test]
fn simulator_reads_the_exact_owned_manifest_without_copying_media_payloads() {
    let jobs = Jobs::default();
    let job = jobs.start("owner", json!({}), json!({})).unwrap();
    let id = job["compileId"].as_str().unwrap();
    assert!(jobs.take_while(|| true).is_some());
    let bytes = br#"{"artifact":{"behavior":{}},"assets":[{"assetId":"frame","base64":"YWJj"}]}"#;
    jobs.append(id, 0, &STANDARD.encode(bytes)).unwrap();
    jobs.finish(id, json!({"resources":{},"fallbacks":[]}))
        .unwrap();
    let status = jobs.status("owner", id).unwrap();
    let artifact = status["result"]["artifactId"].as_str().unwrap();
    let hash = status["result"]["artifactHash"].as_str().unwrap();
    assert!(jobs.simulation_artifact("other", artifact, hash).is_err());
    assert!(jobs
        .simulation_artifact("owner", artifact, "wrong")
        .is_err());
    let manifest = jobs.simulation_artifact("owner", artifact, hash).unwrap();
    assert_eq!(manifest["assets"], json!([]));
    assert_eq!(manifest["artifact"]["behavior"], json!({}));
    assert_eq!(
        jobs.read("owner", artifact, hash, 0).unwrap()["base64"],
        STANDARD.encode(bytes)
    );
}
