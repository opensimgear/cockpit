use super::*;

fn begin(uploads: &Uploads, owner: &str, bytes: &[u8]) -> String {
    let hash = format!("sha256:{:x}", Sha256::digest(bytes));
    uploads.begin(owner, bytes.len(), &hash).unwrap()["uploadId"]
        .as_str()
        .unwrap()
        .to_owned()
}

#[test]
fn upload_assembles_verified_json_and_is_owner_scoped() {
    let uploads = Uploads::default();
    let bytes = br#"{"input":{"kind":"widget"}}"#;
    let id = begin(&uploads, "client-a", bytes);
    assert_eq!(
        uploads.read("client-a", &id).unwrap_err(),
        "Compiler upload is not complete."
    );
    assert!(uploads.read("client-b", &id).is_err());
    let result = uploads
        .append("client-a", &id, 0, &STANDARD.encode(bytes))
        .unwrap();
    assert_eq!(result["offset"], bytes.len());
    assert_eq!(result["complete"], true);
    assert_eq!(
        uploads.read("client-a", &id).unwrap(),
        json!({"input":{"kind":"widget"}})
    );
}

#[test]
fn chunks_require_exact_offsets_and_are_limited_to_48_kib() {
    let uploads = Uploads::default();
    let bytes = vec![b' '; 48 * 1024 + 1];
    let id = begin(&uploads, "client-a", &bytes);
    assert!(uploads
        .append("client-a", &id, 1, &STANDARD.encode(&bytes[..1]))
        .is_err());
    assert!(uploads
        .append("client-a", &id, 0, &STANDARD.encode(&bytes))
        .is_err());
    let first = &bytes[..48 * 1024];
    let first_encoded = STANDARD.encode(first);
    let first_receipt = uploads.append("client-a", &id, 0, &first_encoded).unwrap();
    assert_eq!(first_receipt["offset"], first.len());
    assert_eq!(
        uploads.append("client-a", &id, 0, &first_encoded).unwrap(),
        first_receipt
    );
    assert!(uploads
        .append("client-a", &id, 0, &STANDARD.encode(b"different"))
        .is_err());
    assert!(uploads
        .append(
            "client-a",
            &id,
            first.len() - 1,
            &STANDARD.encode(&bytes[first.len() - 1..])
        )
        .is_err());
    assert!(uploads
        .append("client-a", &id, 1, &STANDARD.encode(&first[1..3]))
        .is_err());
    assert_eq!(
        uploads
            .append(
                "client-a",
                &id,
                first.len(),
                &STANDARD.encode(&bytes[first.len()..])
            )
            .unwrap()["complete"],
        true
    );
}

#[test]
fn upload_chunk_metadata_cannot_exceed_its_budget() {
    let uploads = Uploads::default();
    let body = vec![b' '; MAX_CHUNKS + 1];
    let hash = format!("sha256:{:x}", Sha256::digest(&body));
    let receipt = uploads.begin("owner", body.len(), &hash).unwrap();
    let id = receipt["uploadId"].as_str().unwrap();
    for offset in 0..MAX_CHUNKS {
        uploads.append("owner", id, offset, "IA==").unwrap();
    }
    assert!(uploads.append("owner", id, MAX_CHUNKS, "IA==").unwrap_err().contains("budget"));
    assert_eq!(uploads.append("owner", id, 0, "IA==").unwrap()["offset"],MAX_CHUNKS);
}

#[test]
fn replay_of_final_chunk_reports_completed_retained_offset() {
    let uploads = Uploads::default();
    let bytes = b"{}";
    let id = begin(&uploads, "client-a", bytes);
    let encoded = STANDARD.encode(bytes);
    let receipt = uploads.append("client-a", &id, 0, &encoded).unwrap();
    assert_eq!(receipt["complete"], true);
    assert_eq!(
        uploads.append("client-a", &id, 0, &encoded).unwrap(),
        receipt
    );
}

#[test]
fn oversized_encoded_chunk_is_rejected_before_decode() {
    let uploads = Uploads::default();
    let bytes = vec![b' '; 48 * 1024 + 1];
    let id = begin(&uploads, "client-a", &bytes);
    assert!(uploads
        .append("client-a", &id, 0, &"A".repeat(MAX_ENCODED_CHUNK_BYTES + 1))
        .is_err());
}

#[test]
fn invalid_digest_discards_upload_and_non_json_cannot_be_read() {
    let uploads = Uploads::default();
    let bytes = b"not json";
    let id = begin(&uploads, "client-a", b"12345678");
    let rejected = uploads.append("client-a", &id, 0, &STANDARD.encode(bytes)).unwrap_err();
    assert!(rejected.contains("SHA-256"), "{rejected}");
    assert!(uploads.read("client-a", &id).is_err());

    let hash = format!("sha256:{:x}", Sha256::digest(bytes));
    let id = uploads.begin("client-a", bytes.len(), &hash).unwrap()["uploadId"]
        .as_str()
        .unwrap()
        .to_owned();
    uploads
        .append("client-a", &id, 0, &STANDARD.encode(bytes))
        .unwrap();
    assert!(uploads.read("client-a", &id).is_err());
}

#[test]
fn capacity_and_retirement_release_reserved_uploads() {
    let uploads = Uploads::default();
    let bytes = b"{}";
    let hash = format!("sha256:{:x}", Sha256::digest(bytes));
    uploads.begin("client-a", bytes.len(), &hash).unwrap();
    uploads.begin("client-a", bytes.len(), &hash).unwrap();
    assert!(uploads.begin("client-a", bytes.len(), &hash).is_err());
    uploads.retire_owner("client-a");
    assert!(uploads.begin("client-a", bytes.len(), &hash).is_ok());
    uploads.clear();
    assert!(uploads.begin("client-a", bytes.len(), &hash).is_ok());
}

#[test]
fn declared_length_and_hash_format_are_validated() {
    let uploads = Uploads::default();
    let hash = format!("sha256:{}", "a".repeat(64));
    assert!(uploads.begin("client-a", 0, &hash).is_err());
    assert!(uploads
        .begin("client-a", MAX_UPLOAD_BYTES + 1, &hash)
        .is_err());
    assert!(uploads.begin("client-a", 1, &hash.to_uppercase()).is_err());
}
