//! Checking the ID token of a Craft ID sign-in
//! (<https://openid.net/specs/openid-connect-core-1_0.html#IDTokenValidation>).
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use serde_json::Value;

/// How far the server's clock and the one that `now` comes from may be apart, in seconds.
const LEEWAY: i64 = 60;

/// What the token has to say.
pub(crate) struct Expected<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    /// Unix seconds.
    pub now: i64,
}

/// Whether one of `keys`, the issuer's published key set, signed `token` with RS256, and the token is
/// for this sign-in.
pub(crate) fn is_valid(token: &str, keys: &Value, expected: &Expected<'_>) -> bool {
    check(token, keys, expected).is_some()
}

fn check(token: &str, keys: &Value, expected: &Expected<'_>) -> Option<()> {
    let (signed, signature) = token.rsplit_once('.')?;
    let (header, claims) = signed.split_once('.')?;
    let header = json(header)?;
    // An extension marked critical has to be understood, and none is.
    must(header.get("alg")? == "RS256" && header.get("crit").is_none())?;
    let signature = decode(signature)?;
    let keys = keys.get("keys")?.as_array()?;
    let mut fitting = keys.iter().filter(|key| fits(key, header.get("kid")));
    must(fitting.any(|key| signed_by(key, signed.as_bytes(), &signature).is_some()))?;

    let claims = json(claims)?;
    let text = |name: &str| claims.get(name).and_then(Value::as_str);
    must(text("iss")? == expected.issuer && text("nonce")? == expected.nonce && !text("sub")?.is_empty())?;
    must(claims.get("iat")?.is_number())?;
    let client = expected.client_id;
    let others = match claims.get("aud")? {
        Value::String(one) => {
            must(one == client)?;
            false
        }
        Value::Array(all) => {
            must(all.iter().all(Value::is_string) && all.iter().any(|one| one == client))?;
            all.len() > 1
        }
        _ => return None,
    };
    match claims.get("azp") {
        Some(party) => must(party == client)?,
        None => must(!others)?,
    }
    must(claims.get("exp")?.as_i64()?.saturating_add(LEEWAY) > expected.now)
}

fn must(holds: bool) -> Option<()> {
    holds.then_some(())
}

fn fits(key: &Value, wanted: Option<&Value>) -> bool {
    let is = |name: &str, value: &str| key.get(name).is_none_or(|found| found == value);
    key.get("kty").is_some_and(|kind| kind == "RSA") && is("use", "sig") && is("alg", "RS256") && wanted.is_none_or(|id| key.get("kid") == Some(id))
}

fn signed_by(key: &Value, message: &[u8], signature: &[u8]) -> Option<()> {
    let number = |name: &str| {
        let mut bytes = decode(key.get(name)?.as_str()?)?;
        // The verifier refuses leading zeros.
        bytes.drain(..bytes.iter().take_while(|byte| **byte == 0).count());
        Some(bytes)
    };
    RsaPublicKeyComponents { n: number("n")?, e: number("e")? }.verify(&RSA_PKCS1_2048_8192_SHA256, message, signature).ok()
}

fn json(part: &str) -> Option<Value> {
    serde_json::from_slice(&decode(part)?).ok()
}

fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}
