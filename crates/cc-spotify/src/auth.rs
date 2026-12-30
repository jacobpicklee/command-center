//! Signing in without a secret: a random proof is hashed for Spotify first, and shown when the code becomes tokens.

use crate::{Error, Result, random};
use serde_json::Value;
use std::fmt;
use std::time::{Duration, Instant};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

/// Make a new one for every sign-in.
pub struct Proof(String);

impl Proof {
    pub fn new() -> Result<Proof> {
        Ok(Proof(base64url(&random::bytes::<32>()?)))
    }

    /// `code_challenge`, of the method `S256`.
    pub fn challenge(&self) -> Result<String> {
        let mut hash = [0u8; 32];
        let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, self.0.as_bytes(), &mut hash) };
        status.ok().map_err(|error| Error::Windows(error.message()))?;
        Ok(base64url(&hash))
    }
}

/// What lets us act for the user. `Debug` hides it.
pub struct Tokens {
    /// Gets the next access token. Half a year after signing in it ends.
    pub refresh: String,
    /// For calls, and until when.
    pub access: Option<(String, Instant)>,
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Tokens(hidden)")
    }
}

/// Trades the code that the browser brought. `accounts` is the server.
pub fn exchange(accounts: &str, client_id: &str, code: &str, redirect: &str, proof: &Proof) -> Result<Tokens> {
    let form = [
        ("grant_type", "authorization_code"),
        ("code", code),
        ("redirect_uri", redirect),
        ("client_id", client_id),
        ("code_verifier", &proof.0),
    ];
    ask(accounts, &form, None)
}

/// New tokens for old ones, without asking the user.
pub fn renew(accounts: &str, client_id: &str, refresh: &str) -> Result<Tokens> {
    let form = [("grant_type", "refresh_token"), ("refresh_token", refresh), ("client_id", client_id)];
    ask(accounts, &form, Some(refresh))
}

fn ask(accounts: &str, form: &[(&str, &str)], old: Option<&str>) -> Result<Tokens> {
    let body: Vec<String> = form.iter().map(|(name, value)| format!("{name}={}", escape(value))).collect();
    let headers = [("Content-Type", "application/x-www-form-urlencoded")];
    let url = format!("{accounts}/api/token");
    let answer = cc_net::Client::new()?.post(&url, &headers, body.join("&").as_bytes(), 64 * 1024)?;
    let json: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    match answer.status {
        200 => {}
        429 => return Err(Error::TooMany),
        400 if json["error"] == "invalid_grant" => return Err(Error::SignedOut),
        status => {
            let why = json["error_description"].as_str().or(json["error"].as_str()).unwrap_or_default();
            return Err(Error::Refused(status, why.chars().take(200).collect()));
        }
    }
    let text = |name: &str| json[name].as_str().filter(|t| plain(t)).map(str::to_owned);
    let access = text("access_token").ok_or(Error::Garbled)?;
    // Without a new one the old one stays good.
    let refresh = text("refresh_token").or(old.map(str::to_owned)).ok_or(Error::Garbled)?;
    // A minute less, so that it does not end on the way.
    let lasts = json["expires_in"].as_u64().unwrap_or(0).min(24 * 3600).saturating_sub(60);
    Ok(Tokens { refresh, access: Some((access, Instant::now() + Duration::from_secs(lasts))) })
}

/// Fit for a header and an address as it is.
pub fn plain(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

/// For a form or a query.
pub fn escape(text: &str) -> String {
    let fine = |b: u8| b.is_ascii_alphanumeric() || b"-._~".contains(&b);
    text.bytes().map(|b| if fine(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

pub fn base64url(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let whole = three.iter().fold(0u32, |whole, b| whole << 8 | u32::from(*b)) << (8 * (3 - three.len()));
        for place in 0..=three.len() {
            text.push(LETTERS[(whole >> (18 - 6 * place) & 63) as usize] as char);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The example of RFC 7636.
    #[test]
    fn the_challenge_is_the_one_of_the_standard() {
        let proof = Proof("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(proof.challenge().unwrap(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn addresses_are_escaped() {
        assert_eq!(escape("http://127.0.0.1:1/a b"), "http%3A%2F%2F127.0.0.1%3A1%2Fa%20b");
        assert!(plain("AQ-b_c.d~1") && !plain("a\r\nb") && !plain(""));
    }

    #[test]
    fn tokens_do_not_show_themselves() {
        assert_eq!(format!("{:?}", Tokens { refresh: "abc".into(), access: None }), "Tokens(hidden)");
    }
}
