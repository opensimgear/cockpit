use super::{
    fixture::{claims, header, keys, sign, NOW, SUBJECT},
    *,
};
use serde_json::{json, Value};

const CLIENT: &str = "oaiapp_fixture";
const NONCE: &str = "pending-attempt-nonce";

fn validate(token: &str, keys: &[u8]) -> Result<Identity, &'static str> {
    verify(token, keys, CLIENT, NONCE, Some(SUBJECT), NOW)
}

#[test]
fn validates_a_signed_identity_for_the_current_registration() {
    let mut claims = claims(CLIENT, NONCE);
    let token = sign(&header(), &claims);
    assert_eq!(validate(&token, &keys()).unwrap().subject, SUBJECT);
    assert_eq!(
        verify(&token, &keys(), CLIENT, NONCE, Some("another-account"), NOW).err(),
        Some(WRONG_ACCOUNT)
    );
    claims["aud"] = json!([CLIENT]);
    claims["azp"] = json!(CLIENT);
    claims["email"] = json!("unsafe\naddress@example.invalid");
    let identity = validate(&sign(&header(), &claims), &keys()).unwrap();
    assert_eq!(identity.email, None);
}

#[test]
fn rejects_signatures_and_keys_outside_the_issuer_profile() {
    let claims = claims(CLIENT, NONCE);
    let mut header = header();
    let token = sign(&header, &claims);
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let mut wrong_signature = decode(signature).unwrap();
    wrong_signature[0] ^= 1;
    assert!(validate(
        &format!("{signed}.{}", URL_SAFE_NO_PAD.encode(wrong_signature)),
        &keys()
    )
    .is_err());
    assert!(validate("malformed", &keys()).is_err());
    assert!(validate(&"X".repeat(MAX_TOKEN_LEN + 1), &keys()).is_err());
    assert!(validate(&token, &vec![b'X'; MAX_KEYS_LEN + 1]).is_err());
    assert!(validate(&token, b"{}").is_err());
    let initial: Value = serde_json::from_slice(&keys()).unwrap();
    for (field, value) in [
        ("kid", json!("rotated")),
        ("kty", json!("EC")),
        ("alg", json!("HS256")),
        ("use", json!("enc")),
        ("key_ops", json!(["sign"])),
        ("n", json!("!")),
        ("e", Value::Null),
    ] {
        let mut keys = initial.clone();
        keys["keys"][0][field] = value;
        assert!(
            validate(&token, &serde_json::to_vec(&keys).unwrap()).is_err(),
            "accepted key {field}"
        );
    }
    let duplicate = &initial["keys"][0];
    assert!(validate(
        &token,
        &serde_json::to_vec(&json!({"keys": [duplicate, duplicate]})).unwrap()
    )
    .is_err());
    header["alg"] = json!("none");
    assert!(validate(&sign(&header, &claims), &keys()).is_err());
    header["alg"] = json!(ALGORITHM);
    header["jku"] = json!("https://unrelated.example.invalid/keys");
    assert!(validate(&sign(&header, &claims), &keys()).is_err());
}

#[test]
fn rejects_signed_tokens_for_a_different_attempt_or_account_context() {
    let base = claims(CLIENT, NONCE);
    let keys = keys();
    for (field, value) in [
        ("iss", json!("https://unrelated.example.invalid")),
        ("aud", json!("another-client")),
        ("aud", json!([CLIENT, "untrusted-client"])),
        ("azp", json!("untrusted-client")),
        ("exp", json!(NOW)),
        ("iat", json!(NOW + CLOCK_SKEW + 1)),
        ("iat", json!(NOW + 301)),
        ("nbf", json!(NOW + CLOCK_SKEW + 1)),
        ("nonce", json!("different-nonce")),
        ("sub", json!("")),
    ] {
        let mut claims = base.clone();
        claims[field] = value;
        assert_eq!(
            validate(&sign(&header(), &claims), &keys).err(),
            Some(INVALID),
            "accepted claim {field}"
        );
    }
}
