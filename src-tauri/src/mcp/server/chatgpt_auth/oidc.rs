//! Verify an ID token with keys obtained from the trusted issuer, never from the token header.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use ring::signature::{RsaPublicKeyComponents, RSA_PKCS1_2048_8192_SHA256};
use serde::{de::DeserializeOwned, Deserialize};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const ISSUER: &str = "https://auth.openai.com";
const ALGORITHM: &str = "RS256";
const MAX_TOKEN_LEN: usize = 32 * 1024;
const MAX_KEYS_LEN: usize = 64 * 1024;
const CLOCK_SKEW: u64 = 60;
const INVALID: &str = "ChatGPT returned an invalid sign-in identity.";
const WRONG_ACCOUNT: &str =
    "ChatGPT returned a different account. Choose the linked account and try again.";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    alg: String,
    kid: String,
    #[serde(rename = "typ")]
    _typ: Option<String>,
}

#[derive(Deserialize)]
struct KeySet {
    keys: Vec<Key>,
}

#[derive(Deserialize)]
struct Key {
    kid: Option<String>,
    kty: String,
    alg: Option<String>,
    #[serde(rename = "use")]
    usage: Option<String>,
    key_ops: Option<Vec<String>>,
    n: Option<String>,
    e: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    Single(String),
    Multiple(Vec<String>),
}

impl Audience {
    fn matches(&self, client: &str) -> bool {
        match self {
            Self::Single(audience) => audience == client,
            Self::Multiple(audiences) => audiences.as_slice() == [client],
        }
    }
}

#[derive(Deserialize)]
struct Claims {
    iss: String,
    aud: Audience,
    azp: Option<String>,
    exp: u64,
    iat: u64,
    nbf: Option<u64>,
    nonce: Option<String>,
    auth_time: Option<u64>,
    sub: String,
    email: Option<String>,
}

pub(super) struct Identity {
    pub(super) subject: String,
    pub(super) email: Option<String>,
}

pub(super) fn verify(
    token: &str,
    issuer_keys: &[u8],
    client: &str,
    nonce: &str,
    expected_subject: Option<&str>,
    now: u64,
) -> Result<Identity, &'static str> {
    let claims = verified_claims(token, issuer_keys, client, now)?;
    if nonce.is_empty()
        || !claims
            .nonce
            .as_deref()
            .is_some_and(|value| bool::from(value.as_bytes().ct_eq(nonce.as_bytes())))
    {
        return Err(INVALID);
    }
    if expected_subject.is_some_and(|subject| subject != claims.sub) {
        return Err(WRONG_ACCOUNT);
    }
    Ok(Identity {
        subject: claims.sub,
        email: claims.email.filter(|email| bounded_identifier(email, 320)),
    })
}

/// The original token comes from the authenticated native vault and was verified at sign-in.
pub(super) fn verify_refreshed(
    token: &str,
    original: &str,
    issuer_keys: &[u8],
    client: &str,
    subject: &str,
    now: u64,
) -> Result<(), &'static str> {
    let claims = verified_claims(token, issuer_keys, client, now)?;
    if claims.sub != subject {
        return Err(WRONG_ACCOUNT);
    }
    let (_, payload) = original
        .rsplit_once('.')
        .and_then(|(signed, _)| signed.split_once('.'))
        .ok_or(INVALID)?;
    let previous: Claims = decode_json(payload)?;
    if claims.iat < previous.iat
        || claims.azp != previous.azp
        || claims
            .auth_time
            .is_some_and(|time| Some(time) != previous.auth_time)
        || claims
            .nonce
            .as_ref()
            .is_some_and(|nonce| Some(nonce) != previous.nonce.as_ref())
    {
        return Err(INVALID);
    }
    Ok(())
}

fn verified_claims(
    token: &str,
    issuer_keys: &[u8],
    client: &str,
    now: u64,
) -> Result<Claims, &'static str> {
    if token.len() > MAX_TOKEN_LEN || issuer_keys.len() > MAX_KEYS_LEN {
        return Err(INVALID);
    }
    let (signed, signature) = token.rsplit_once('.').ok_or(INVALID)?;
    let (header, claims) = signed.split_once('.').ok_or(INVALID)?;
    let header: Header = decode_json(header)?;
    if header.alg != ALGORITHM || !bounded_identifier(&header.kid, 128) {
        return Err(INVALID);
    }
    let keys: KeySet = serde_json::from_slice(issuer_keys).map_err(|_| INVALID)?;
    let mut matching = keys
        .keys
        .into_iter()
        .filter(|key| key.kid.as_deref() == Some(&header.kid));
    let key = matching.next().ok_or(INVALID)?;
    if matching.next().is_some()
        || key.kty != "RSA"
        || key
            .alg
            .as_deref()
            .is_some_and(|algorithm| algorithm != ALGORITHM)
        || key.usage.as_deref().is_some_and(|usage| usage != "sig")
        || key.key_ops.is_some_and(|ops| ops.as_slice() != ["verify"])
    {
        return Err(INVALID);
    }
    let public_key = RsaPublicKeyComponents {
        n: decode(key.n.as_deref().ok_or(INVALID)?)?,
        e: decode(key.e.as_deref().ok_or(INVALID)?)?,
    };
    public_key
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            signed.as_bytes(),
            &decode(signature)?,
        )
        .map_err(|_| INVALID)?;

    let claims: Claims = decode_json(claims)?;
    let future_limit = now.saturating_add(CLOCK_SKEW);
    if claims.iss != ISSUER
        || !claims.aud.matches(client)
        || claims.azp.as_deref().is_some_and(|party| party != client)
        || claims.exp <= now
        || claims.iat >= claims.exp
        || claims.iat > future_limit
        || claims
            .nbf
            .is_some_and(|start| start > future_limit || start >= claims.exp)
        || !bounded_identifier(&claims.sub, 255)
    {
        return Err(INVALID);
    }
    Ok(claims)
}

fn bounded_identifier(value: &str, max: usize) -> bool {
    !value.is_empty()
        && value.len() <= max
        && !value.chars().any(|c| c.is_control() || c.is_whitespace())
}

fn decode(value: &str) -> Result<Vec<u8>, &'static str> {
    URL_SAFE_NO_PAD.decode(value).map_err(|_| INVALID)
}

fn decode_json<T: DeserializeOwned>(value: &str) -> Result<T, &'static str> {
    let json = Zeroizing::new(decode(value)?);
    serde_json::from_slice(&json).map_err(|_| INVALID)
}

#[cfg(any(test, debug_assertions))]
#[path = "oidc_fixture.rs"]
pub(super) mod fixture;

#[cfg(test)]
#[path = "oidc_tests.rs"]
mod tests;
