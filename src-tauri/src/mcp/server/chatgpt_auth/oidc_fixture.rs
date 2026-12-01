use super::*;
use ring::{
    rand::SystemRandom,
    signature::{RsaKeyPair, RSA_PKCS1_SHA256},
};
use serde_json::{json, Value};

const KEY_FILE: &str = include_str!("oidc_fixture_key.json");
const KEY_ID: &str = "cockpit-test-rsa-key";
pub(in crate::mcp::chatgpt_auth) const SUBJECT: &str = "cockpit-fixture-subject";
pub(in crate::mcp::chatgpt_auth) const EMAIL: &str = "cockpit@example.invalid";
pub(super) const NOW: u64 = 1_800_000_000;

pub(in crate::mcp::chatgpt_auth) fn claims(client: &str, nonce: &str) -> Value {
    json!({
        "iss": ISSUER, "aud": client, "nonce": nonce,
        "sub": SUBJECT, "email": EMAIL, "iat": NOW - 5, "exp": NOW + 300,
    })
}

pub(in crate::mcp::chatgpt_auth) fn header() -> Value {
    json!({"alg": ALGORITHM, "kid": KEY_ID, "typ": "JWT"})
}

pub(in crate::mcp::chatgpt_auth) fn keys() -> Vec<u8> {
    let fixture: Value = serde_json::from_str(KEY_FILE).expect("valid synthetic signing fixture");
    serde_json::to_vec(&json!({"keys": fixture["keys"]})).expect("serialize synthetic JWKS")
}

pub(in crate::mcp::chatgpt_auth) fn sign(header: &Value, claims: &Value) -> Zeroizing<String> {
    let fixture: Value = serde_json::from_str(KEY_FILE).expect("valid synthetic signing fixture");
    let pkcs8 = Zeroizing::new(
        decode(fixture["pkcs8"].as_str().expect("synthetic signing key"))
            .expect("base64 signing key"),
    );
    let key = RsaKeyPair::from_pkcs8(&pkcs8).expect("valid synthetic RSA key");
    let encode =
        |json| URL_SAFE_NO_PAD.encode(serde_json::to_vec(json).expect("serialize synthetic JWT"));
    let mut signed = Zeroizing::new(format!("{}.{}", encode(header), encode(claims)));
    let mut signature = vec![0; key.public().modulus_len()];
    key.sign(
        &RSA_PKCS1_SHA256,
        &SystemRandom::new(),
        signed.as_bytes(),
        &mut signature,
    )
    .expect("sign synthetic ID token");
    signed.push('.');
    URL_SAFE_NO_PAD.encode_string(signature, &mut signed);
    signed
}
