use super::*;
use serde_json::json;

fn publication() -> Value {
    json!({
        "document": {"version": 2, "id": "panel", "ui": {"title": "Saved"}},
        "assets": [],
        "publicationHash": format!("sha256:{}", "a".repeat(64)),
    })
}

fn upload_bytes(publication: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "canonicalDocument":publication["document"].to_string(),
        "publicationHash":publication["publicationHash"],
        "assets":publication["assets"],
    }))
    .unwrap()
}

fn start(save: &mut SavePublication, host_token: &str) -> String {
    let status = json!({});
    save.admit("companion_status", &status).unwrap();
    save.record(
        "companion_status",
        &status,
        &json!({"host":{"snapshotToken":host_token}}),
    )
    .unwrap();
    let size = upload_bytes(&save.publication).len();
    let begin = json!({"size":size});
    save.admit("companion_publish_begin", &begin).unwrap();
    save.record(
        "companion_publish_begin",
        &begin,
        &json!({"uploadId":"upload-1"}),
    )
    .unwrap();
    "upload-1".into()
}

fn upload(save: &mut SavePublication, id: &str) {
    let bytes = upload_bytes(&save.publication);
    for (index, chunk) in bytes.chunks(MAX_CHUNK).enumerate() {
        let payload = json!({"uploadId":id,"offset":index * MAX_CHUNK,"bytes":chunk});
        let received = payload["offset"].as_u64().unwrap() as usize + chunk.len();
        save.admit("companion_publish_chunk", &payload).unwrap();
        save.record(
            "companion_publish_chunk",
            &payload,
            &json!({"received":received}),
        )
        .unwrap();
    }
}

#[test]
fn save_publication_requires_exact_native_flow_and_returns_only_acknowledged_commit() {
    let publication = publication();
    let token = "runtime:7";
    let mut save = SavePublication::new(publication, token.into());
    assert!(save.selection().is_none());
    assert!(save
        .admit("companion_publish_begin", &json!({"size":1}))
        .is_err());

    let id = start(&mut save, token);
    upload(&mut save, &id);
    let commit = json!({
        "uploadId":id,
        "selection":{"expectedHostToken":token,"companionIds":["screen-1"]},
    });
    save.admit("companion_publish_commit", &commit).unwrap();
    let ack = json!({"selectionCommitted":true,"panelSaved":{"publicationHash":save.publication["publicationHash"]},"panelSaveApplication":{"state":"inactive"}});
    save.record("companion_publish_commit", &commit, &ack)
        .unwrap();
    assert_eq!(save.selection(), Some(&ack));
    assert!(save.admit("companion_publish_commit", &commit).is_err());
}

#[test]
fn save_publication_rejects_stale_selection_and_non_save_commit() {
    let token = "runtime:8";
    let mut save = SavePublication::new(publication(), token.into());
    let id = start(&mut save, token);
    upload(&mut save, &id);
    let mut commit = json!({
        "uploadId":id,
        "saveAsLatest":true,
        "selection":{"expectedHostToken":"runtime:7"},
    });
    assert!(save.admit("companion_publish_commit", &commit).is_err());
    commit["selection"]["expectedHostToken"] = json!(token);
    commit["saveAsLatest"] = json!(false);
    assert!(save.admit("companion_publish_commit", &commit).is_err());
    commit["saveAsLatest"] = json!(true);
    commit["unexpected"] = json!(true);
    assert!(save.admit("companion_publish_commit", &commit).is_err());
}

#[test]
fn save_publication_enforces_upload_id_offset_chunk_and_uploaded_content() {
    let token = "runtime:9";
    let mut save = SavePublication::new(publication(), token.into());
    let id = start(&mut save, token);
    let mut wrong_id = json!({"uploadId":"other","offset":0,"bytes":[1]});
    assert!(save.admit("companion_publish_chunk", &wrong_id).is_err());
    wrong_id["uploadId"] = json!(id);
    wrong_id["offset"] = json!(1);
    assert!(save.admit("companion_publish_chunk", &wrong_id).is_err());
    wrong_id["offset"] = json!(0);
    wrong_id["bytes"] = json!(vec![0; MAX_CHUNK + 1]);
    assert!(save.admit("companion_publish_chunk", &wrong_id).is_err());

    let bytes = upload_bytes(&publication());
    let mut altered = bytes;
    let index = altered.iter().position(|byte| *byte == b'S').unwrap();
    altered[index] = b'X';
    for (index, chunk) in altered.chunks(MAX_CHUNK).enumerate() {
        let payload = json!({"uploadId":id,"offset":index * MAX_CHUNK,"bytes":chunk});
        let received = payload["offset"].as_u64().unwrap() as usize + chunk.len();
        save.admit("companion_publish_chunk", &payload).unwrap();
        if index + 1 == altered.chunks(MAX_CHUNK).len() {
            assert!(save
                .record(
                    "companion_publish_chunk",
                    &payload,
                    &json!({"received":received})
                )
                .is_err());
        } else {
            save.record(
                "companion_publish_chunk",
                &payload,
                &json!({"received":received}),
            )
            .unwrap();
        }
    }
}

#[test]
fn save_publication_checks_status_snapshot_and_rejects_commands_outside_flow() {
    let mut save = SavePublication::new(publication(), "runtime:10".into());
    assert!(save.admit("companion_prune", &json!({})).is_err());
    let status = json!({});
    assert!(save
        .record(
            "companion_status",
            &status,
            &json!({"host":{"snapshotToken":"runtime:9"}}),
        )
        .is_err());
    save.admit("companion_status", &status).unwrap();
    assert!(save
        .admit("companion_status", &json!({"listenerOnly":true}))
        .is_err());
}
