//! Corporate Clash, https://corporateclash.net

use crate::net::Web;
use crate::{Error, Game, GameFile, Launch, Result, Status, Token, failed, sha1};
use cc_net::{Client, Response};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

const API: &str = "https://corporateclash.net/api/launcher/v1";
const GAME_INFO: &str = "https://corporateclash.net/api/v1/game_info.js";
const LAUNCHER_VERSION: &str = "https://corporateclash.net/api/v1/launcher/pyside/version.js";
/// The version of the official launcher that everything here was compared with.
const KNOWN_LAUNCHER: &str = "23";
/// The others are for testers, and have their own folders.
const REALM: &str = "production";
const EXE: &str = "CorporateClash.exe";

const MOST: usize = 1 << 20;
const MOST_MANIFEST: usize = 8 << 20;

pub struct Clash;

impl Game for Clash {
    fn id(&self) -> &'static str {
        "clash"
    }
    fn name(&self) -> &'static str {
        "Corporate Clash"
    }
    fn icon(&self) -> &'static [u8] {
        include_bytes!("clash.png")
    }
    fn characters(&self) -> (&'static str, u8) {
        ("toon", 6)
    }
    fn folder(&self) -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Corporate Clash"))
    }

    fn status(&self, net: &Client) -> Result<Status> {
        status(net)
    }
    fn sign_in(&self, net: &Client, user: &str, password: &str) -> Result<Token> {
        sign_in(net, user, password)
    }
    fn sign_out(&self, net: &Client, token: &Token) -> Result<()> {
        sign_out(net, token)
    }
    fn files(&self, net: &Client, token: &Token) -> Result<Vec<GameFile>> {
        files(net, token)
    }
    fn launch(&self, net: &Client, token: &Token, name: &str, slot: Option<u8>) -> Result<Launch> {
        match self.folder() {
            Some(folder) if folder.join(EXE).is_file() => launch(net, &folder, token, name, slot),
            _ => failed("Corporate Clash is not installed"),
        }
    }
}

fn status(net: &dyn Web) -> Result<Status> {
    let response = net.get(GAME_INFO, &[], MOST)?;
    if response.status != 200 {
        return Err(cc_net::Error::Status(response.status).into());
    }
    let info = answer(&response)?;
    let text = |name| info.get(name).and_then(Value::as_str).and_then(|text| sentence(text, &[]));
    let closed = is_true(&info, "production_closed").then(|| text("production_closed_reason").unwrap_or_else(closed));
    Ok(Status {
        version: text("version").unwrap_or_default(),
        players: info.get("num_toons").and_then(Value::as_u64).and_then(|n| n.try_into().ok()),
        closed,
        notice: launcher_changed(net)
            .then(|| "The official launcher has changed, so updating the game may no longer work here".to_string()),
    })
}

/// No answer is no change.
fn launcher_changed(net: &dyn Web) -> bool {
    net.get(LAUNCHER_VERSION, &[], 4096)
        .is_ok_and(|r| r.status == 200 && String::from_utf8_lossy(&r.body).trim() != KNOWN_LAUNCHER)
}

fn closed() -> String {
    "The game is closed right now".into()
}

fn sign_in(net: &dyn Web, user: &str, password: &str) -> Result<Token> {
    if user.trim().is_empty() || password.is_empty() {
        return failed("Type your user name and your password");
    }
    let body = json!({ "username": user, "password": password, "friendly": "command-center" }).to_string();
    let response =
        net.post(&format!("{API}/register"), &[("Content-Type", "application/json")], body.as_bytes(), MOST)?;
    let answer = answer(&response)?;
    let given = answer.get("token").and_then(Value::as_str).unwrap_or_default();
    if !is_true(&answer, "status") {
        return Err(refusal(&response, &answer, &[password, given]));
    }
    Token::new(given.to_string()).map_or_else(|| failed(NONSENSE), Ok)
}

fn sign_out(net: &dyn Web, token: &Token) -> Result<()> {
    let response = net.post(&format!("{API}/revoke_self"), &[("Authorization", &bearer(token))], &[], MOST)?;
    match answer(&response) {
        Ok(answer) if !is_true(&answer, "status") => Err(refusal(&response, &answer, &[&token.0])),
        // It was not valid any more, which is the same.
        Ok(_) | Err(Error::SignedOut) => Ok(()),
        Err(e) => Err(e),
    }
}

/// What the account may play on, and where that is.
struct Realm(Map<String, Value>);

impl Realm {
    fn get(net: &dyn Web, token: &Token) -> Result<Realm> {
        let response = net.get(&format!("{API}/metadata"), &[("Authorization", &bearer(token))], MOST)?;
        let mut answer = answer(&response)?;
        let Some(Value::Array(realms)) = answer.remove("realms") else {
            return Err(refusal(&response, &answer, &[&token.0]));
        };
        let ours = realms.into_iter().find_map(|realm| match realm {
            Value::Object(realm) if realm.get("slug").and_then(Value::as_str) == Some(REALM) => Some(Realm(realm)),
            _ => None,
        });
        ours.map_or_else(|| failed("This account may not play on the normal server"), Ok)
    }

    /// The reason is filled in even when it is open.
    fn closed(&self, token: &Token) -> Option<String> {
        let reason = self.0.get("closed_reason").and_then(Value::as_str);
        is_true(&self.0, "closed").then(|| reason.and_then(|text| sentence(text, &[&token.0])).unwrap_or_else(closed))
    }

    fn game_server(&self) -> Result<&str> {
        let server = self.0.get("hostname").and_then(Value::as_str).unwrap_or_default();
        let (host, port) = server.split_once(':').map_or((server, None), |(host, port)| (host, Some(port)));
        if is_theirs(host) && port.is_none_or(|port| port.parse::<u16>().is_ok()) {
            Ok(server)
        } else {
            failed(ELSEWHERE)
        }
    }

    fn manifest(&self, platform: &str) -> Result<&str> {
        let url = self.0.get("manifests").and_then(|all| all.get(platform)).and_then(Value::as_str);
        url.filter(|url| is_their_url(url)).map_or_else(|| failed(ELSEWHERE), Ok)
    }

    /// Its name and address.
    fn download_server(&self) -> Result<(&str, &str)> {
        let first = self.0.get("downloadservers").and_then(|all| all.get(0));
        let text = |name| first.and_then(|server| server.get(name)).and_then(Value::as_str).unwrap_or_default();
        let url = text("base_url");
        // Without the slash, the first file name would become a part of the host.
        if is_their_url(url) && url.ends_with('/') { Ok((text("name"), url)) } else { failed(ELSEWHERE) }
    }
}

#[derive(Deserialize)]
struct Manifest {
    files: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    #[serde(rename = "filePath")]
    path: String,
    sha1: String,
}

fn files(net: &dyn Web, token: &Token) -> Result<Vec<GameFile>> {
    let realm = Realm::get(net, token)?;
    let (server, base) = realm.download_server()?;
    let mut all = Vec::new();
    for platform in ["resources", "windows"] {
        // Without the token: they are public.
        let response = net.get(realm.manifest(platform)?, &[], MOST_MANIFEST)?;
        if response.status != 200 {
            return Err(cc_net::Error::Status(response.status).into());
        }
        let Ok(manifest) = serde_json::from_slice::<Manifest>(&response.body) else { return failed(NONSENSE) };
        if manifest.files.is_empty() {
            return failed("The server lists no files for the game");
        }
        for Entry { path, sha1 } in manifest.files {
            let Some(sha1) = sha1::from_hex(&sha1) else { return failed(NONSENSE) };
            let url = format!("{base}{}", key(server, &path)?);
            all.push(GameFile { path, sha1, url });
        }
    }
    Ok(all)
}

/// Where a file is on the download server.
fn key(server: &str, path: &str) -> Result<String> {
    let platform = if path.starts_with("resources") { "resources" } else { "windows" };
    if server.to_lowercase().contains("cloudflare") {
        return Ok(format!("{platform}/{}.gz", escape(path)));
    }
    match sha1::of(format!("{path}{platform}").as_bytes()) {
        Ok(digest) => Ok(sha1::to_hex(&digest)),
        Err(e) => failed(format!("Windows cannot compute a SHA-1: {}", crate::reason(&e))),
    }
}

/// So that a `#` or `?` in a name does not end the address.
fn escape(path: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"-._~/!$&'()*+,;=@".contains(&b);
    path.bytes().map(|b| if plain(b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

fn launch(net: &dyn Web, folder: &Path, token: &Token, name: &str, slot: Option<u8>) -> Result<Launch> {
    let realm = Realm::get(net, token)?;
    if let Some(why) = realm.closed(token) {
        return failed(why);
    }
    let server = realm.game_server()?.to_string();
    let headers = [("Authorization", &*bearer(token)), ("x-realm", REALM)];
    let response = net.post(&format!("{API}/login"), &headers, &[], MOST)?;
    let answer = answer(&response)?;
    let cookie = answer.get("token").and_then(Value::as_str).unwrap_or_default();
    if !is_true(&answer, "status") || answer.get("success") == Some(&Value::Bool(false)) {
        return Err(refusal(&response, &answer, &[&token.0, cookie]));
    }
    if cookie.is_empty() || cookie.contains(|c: char| c.is_control()) {
        return failed(NONSENSE);
    }
    let mut environment = vec![
        ("TT_PLAYCOOKIE", cookie.to_string()),
        ("TT_GAMESERVER", server),
        ("LAUNCHER_USER", name.to_string()),
        ("REALM", REALM.to_string()),
        ("SENTRY_ENVIRONMENT", REALM.to_string()),
    ];
    environment.extend(slot.map(|slot| ("FORCE_TOON_SLOT", slot.to_string())));
    Ok(Launch { exe: folder.join(EXE), folder: folder.into(), environment })
}

const NONSENSE: &str = "The server's answer makes no sense. Try again later";
const ELSEWHERE: &str = "The server names an address that does not belong to Corporate Clash";

fn bearer(token: &Token) -> String {
    format!("Bearer {}", token.0)
}

/// The answer as an object, whatever its status: refusals come as objects too.
fn answer(response: &Response) -> Result<Map<String, Value>> {
    match serde_json::from_slice(&response.body) {
        Ok(Value::Object(answer)) if is_true(&answer, "bad_token") => Err(Error::SignedOut),
        Ok(Value::Object(answer)) => Ok(answer),
        // Errors of the parser are not passed on, as they can quote the answer.
        _ if !(200..300).contains(&response.status) => Err(cc_net::Error::Status(response.status).into()),
        _ => failed(NONSENSE),
    }
}

fn is_true(answer: &Map<String, Value>, name: &str) -> bool {
    match answer.get(name) {
        None | Some(Value::Null) => false,
        Some(Value::Bool(value)) => *value,
        Some(Value::Number(number)) => number.as_f64() != Some(0.0),
        Some(Value::String(text)) => !matches!(text.to_lowercase().as_str(), "" | "0" | "false"),
        Some(_) => true,
    }
}

/// In the server's words if it has some.
fn refusal(response: &Response, answer: &Map<String, Value>, secrets: &[&str]) -> Error {
    let said = |name| answer.get(name).and_then(Value::as_str).and_then(|text| sentence(text, secrets));
    let why = said("message").or_else(|| said("reason")).unwrap_or_else(|| {
        if is_true(answer, "toonstep") {
            "Corporate Clash wants to make sure that it is you. Look into your e-mail, and try again after".into()
        } else if !(200..300).contains(&response.status) {
            cc_net::Error::Status(response.status).to_string()
        } else {
            "The server refused, but does not say why".into()
        }
    });
    Error::Failed(why)
}

/// Text from the server on one line, if there is any. Not if it repeats a secret back.
fn sentence(text: &str, secrets: &[&str]) -> Option<String> {
    if secrets.iter().any(|secret| !secret.is_empty() && text.contains(secret)) {
        return None;
    }
    let words: Vec<&str> =
        text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    let line: String = words.join(" ").chars().take(300).collect();
    (!line.is_empty()).then_some(line)
}

fn is_theirs(host: &str) -> bool {
    let plain = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let host = host.to_ascii_lowercase();
    host.split('.').all(plain) && (host == "corporateclash.net" || host.ends_with(".corporateclash.net"))
}

/// `https`, no login, no port, and nothing after the path.
fn is_their_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split_once('/').map_or(rest, |(host, _)| host);
    is_theirs(host) && rest.bytes().all(|b| b.is_ascii_graphic() && !b"\\?#\"<>".contains(&b))
}

#[cfg(test)]
#[path = "clash_tests.rs"]
mod tests;
