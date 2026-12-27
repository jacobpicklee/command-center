//! Signing in without a secret: a random proof is hashed for Discord first, and shown when the code becomes a token.

use crate::{Error, Result};
use serde_json::{Value, json};
use std::fmt;
use windows::Win32::Security::Cryptography::{
    BCRYPT_SHA256_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, BCryptHash,
};

/// Make a new one for every `AUTHORIZE`.
pub struct Proof(String);

impl Proof {
    pub fn new() -> Result<Proof> {
        let mut bytes = [0u8; 32];
        let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
        status.ok().map_err(|error| Error::Closed(error.message()))?;
        Ok(Proof(base64url(&bytes)))
    }

    /// `code_challenge`, of the method `S256`.
    pub fn challenge(&self) -> Result<String> {
        let mut hash = [0u8; 32];
        let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, self.0.as_bytes(), &mut hash) };
        status.ok().map_err(|error| Error::Closed(error.message()))?;
        Ok(base64url(&hash))
    }
}

/// Lets its holder act for the account, within what was allowed. `Debug` hides it.
pub struct Token {
    access: String,
    /// Gets a new token, once.
    refresh: String,
    /// Seconds since 1970.
    made: u64,
    ends: u64,
    /// What the user allowed, with spaces between.
    scopes: String,
}

impl Token {
    /// For `AUTHENTICATE` only.
    pub fn secret(&self) -> &str {
        &self.access
    }

    pub fn allows(&self, scope: &str) -> bool {
        self.scopes.split(' ').any(|one| one == scope)
    }

    pub fn is_over(&self) -> bool {
        // A minute early, so that it does not end on the way.
        now() + 60 >= self.ends
    }

    pub fn is_half_over(&self) -> bool {
        now() >= self.made + self.ends.saturating_sub(self.made) / 2
    }

    /// Trades it for a new one, without asking the user. This one is used up then.
    pub fn renew(&self, client_id: &str) -> Result<Token> {
        ask(&[("grant_type", "refresh_token"), ("client_id", client_id), ("refresh_token", &self.refresh)])
    }

    pub(crate) fn pack(&self) -> String {
        json!({
            "access": self.access,
            "refresh": self.refresh,
            "made": self.made,
            "ends": self.ends,
            "scopes": self.scopes,
        })
        .to_string()
    }

    pub(crate) fn unpack(bytes: &[u8]) -> Option<Token> {
        let json: Value = serde_json::from_slice(bytes).ok()?;
        let text = |name: &str| json[name].as_str().filter(|t| plain(t)).map(str::to_owned);
        Some(Token {
            access: text("access")?,
            refresh: text("refresh")?,
            made: json["made"].as_u64()?,
            ends: json["ends"].as_u64()?,
            scopes: json["scopes"].as_str().unwrap_or_default().to_owned(),
        })
    }

    #[cfg(test)]
    pub(crate) fn invented(access: &str) -> Token {
        Token {
            access: access.into(),
            refresh: "invented".into(),
            made: now(),
            ends: now() + 1000,
            scopes: "rpc identify".into(),
        }
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Token(hidden)")
    }
}

fn now() -> u64 {
    std::time::UNIX_EPOCH.elapsed().map_or(0, |since| since.as_secs())
}

/// Trades the code of an `AUTHORIZE` for a token.
pub fn exchange(client_id: &str, code: &str, proof: &Proof) -> Result<Token> {
    ask(&[("grant_type", "authorization_code"), ("client_id", client_id), ("code", code), ("code_verifier", &proof.0)])
}

/// Needs no escaping in a form.
fn plain(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}

fn ask(form: &[(&str, &str)]) -> Result<Token> {
    if !form.iter().all(|(_, value)| plain(value)) {
        return Err(Error::Garbled("a code with strange characters"));
    }
    let body: Vec<String> = form.iter().map(|(name, value)| format!("{name}={value}")).collect();
    let headers = [("Content-Type", "application/x-www-form-urlencoded")];
    let client = cc_net::Client::new().map_err(Error::Net)?;
    let answer = client
        .post("https://discord.com/api/v10/oauth2/token", &headers, body.join("&").as_bytes(), 64 * 1024)
        .map_err(Error::Net)?;
    let json: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    if answer.status != 200 {
        let why = json["error_description"].as_str().or(json["error"].as_str()).unwrap_or("no reason given");
        return Err(Error::Refused(answer.status.into(), why.chars().take(200).collect()));
    }
    let text = |name: &str| json[name].as_str().filter(|t| plain(t)).map(str::to_owned);
    let (Some(access), Some(refresh), Some(lasts)) =
        (text("access_token"), text("refresh_token"), json["expires_in"].as_u64())
    else {
        return Err(Error::Garbled("no token"));
    };
    let made = now();
    let scopes = json["scope"].as_str().unwrap_or_default().to_owned();
    Ok(Token { access, refresh, made, ends: made.saturating_add(lasts), scopes })
}

fn base64url(bytes: &[u8]) -> String {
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

    #[test]
    fn base64url_has_no_padding() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
    }

    /// The example of RFC 7636.
    #[test]
    fn the_challenge_is_the_one_of_the_standard() {
        let proof = Proof("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into());
        assert_eq!(proof.challenge().unwrap(), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
    }

    #[test]
    fn a_token_does_not_show_itself() {
        assert_eq!(format!("{:?}", Token::invented("abc")), "Token(hidden)");
    }

    #[test]
    fn a_kept_token_comes_back_and_nonsense_does_not() {
        let token = Token::unpack(Token::invented("abc").pack().as_bytes()).unwrap();
        assert_eq!((token.secret(), token.refresh.as_str()), ("abc", "invented"));
        assert!(!token.is_over() && !token.is_half_over());
        assert!(token.allows("rpc") && !token.allows("rp"));
        for wrong in ["", "{}", r#"{"access":"a&b","refresh":"c","made":1,"ends":2}"#] {
            assert!(Token::unpack(wrong.as_bytes()).is_none(), "{wrong}");
        }
    }

    #[test]
    fn a_token_gets_old() {
        let token = |made: u64, ends: u64| Token { made: now() - made, ends: now() + ends, ..Token::invented("a") };
        assert!(!token(10, 1000).is_half_over() && token(1000, 900).is_half_over());
        assert!(token(1000, 30).is_over() && !token(1000, 900).is_over());
    }
}
