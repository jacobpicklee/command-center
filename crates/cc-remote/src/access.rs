//! Who may see the page: only the person this PC belongs to in Tailscale.
//!
//! `tailscale serve` writes the name of whoever asks into each request, and removes one that was there before. But a
//! website that is open on this PC can send requests to it as well, so the address and the origin have to be right too.

use crate::http::{Request, Response};
use cc_base::log;
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    login: String,
    /// This PC's name in the tailnet, such as `pc.example.ts.net`.
    host: String,
}

/// Asks Tailscale at the first request, and keeps the answer.
#[derive(Default)]
pub struct Access(Mutex<Option<Owner>>);

impl Access {
    /// The refusal, if there is one.
    pub fn refuse(&self, request: &Request) -> Option<Response> {
        // Not from Tailscale. That is not worth asking it.
        if request.header("Tailscale-User-Login").is_none() {
            return Some(no());
        }
        let mut owner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if owner.is_none() {
            *owner = ask_tailscale();
        }
        match &*owner {
            Some(owner) => (!allowed(owner, request)).then(no),
            None => Some(Response::error(503, "Tailscale on the PC does not say who it belongs to.")),
        }
    }
}

fn no() -> Response {
    Response::error(403, "This page is only for the owner of the PC, through Tailscale.")
}

fn allowed(owner: &Owner, request: &Request) -> bool {
    let Some(host) = request.header("Host") else { return false };
    let name = host.split(':').next().unwrap_or_default();
    // A browser says from which site an order comes.
    let own_origin = || request.header("Origin") == Some(&format!("https://{host}"));
    request.header("Tailscale-User-Login").is_some_and(|login| login.eq_ignore_ascii_case(&owner.login))
        && name.eq_ignore_ascii_case(&owner.host)
        && (request.method == "GET" || own_origin())
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Status {
    #[serde(rename = "Self")]
    own: Device,
    user: HashMap<String, User>,
}

#[derive(Deserialize)]
struct Device {
    #[serde(rename = "DNSName")]
    name: String,
    #[serde(rename = "UserID")]
    user: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct User {
    login_name: String,
}

fn owner(status: &str) -> Option<Owner> {
    let status: Status = serde_json::from_str(status).ok()?;
    let login = status.user.get(&status.own.user.to_string())?.login_name.clone();
    let host = status.own.name.trim_end_matches('.').to_string();
    (!login.is_empty() && !host.is_empty()).then_some(Owner { login, host })
}

fn ask_tailscale() -> Option<Owner> {
    let folder = std::env::var_os("ProgramFiles").map(PathBuf::from)?;
    let started = Command::new(folder.join(r"Tailscale\tailscale.exe"))
        .args(["status", "--json", "--peers=false"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
    let mut child = started.inspect_err(|e| log!("Tailscale does not start: {e}")).ok()?;
    let out = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::Builder::new().stack_size(128 * 1024).spawn(move || {
        let mut text = String::new();
        let _ = out.take(1 << 20).read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let text = reader.ok().and_then(|_| rx.recv_timeout(Duration::from_secs(5)).ok());
    // Has ended by now, or hangs.
    let _ = child.kill();
    let _ = child.wait();
    let owner = text.as_deref().and_then(owner);
    if owner.is_none() {
        log!("Tailscale does not say who this PC belongs to");
    }
    owner
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOGIN: (&str, &str) = ("Tailscale-User-Login", "me@example.com");
    const HOST: (&str, &str) = ("Host", "pc.example.ts.net:8443");
    const ORIGIN: (&str, &str) = ("Origin", "https://pc.example.ts.net:8443");

    fn may(method: &str, headers: &[(&str, &str)]) -> bool {
        let owner = Owner { login: "me@example.com".into(), host: "pc.example.ts.net".into() };
        allowed(&owner, &Request::with(method, "/", headers))
    }

    #[test]
    fn only_the_owner() {
        assert!(may("GET", &[LOGIN, HOST]));
        assert!(!may("GET", &[HOST]));
        assert!(!may("GET", &[("Tailscale-User-Login", "friend@example.com"), HOST]));
        assert!(!may("GET", &[LOGIN, ("Tailscale-User-Login", "friend@example.com"), HOST]));
    }

    #[test]
    fn no_other_website() {
        // One that has its own name lead to this PC.
        assert!(!may("GET", &[LOGIN, ("Host", "evil.example:47810")]));
        assert!(!may("GET", &[LOGIN, ("Host", "127.0.0.1:47810")]));
        assert!(!may("GET", &[LOGIN]));
        assert!(may("POST", &[LOGIN, HOST, ORIGIN]));
        assert!(!may("POST", &[LOGIN, HOST]));
        assert!(!may("POST", &[LOGIN, HOST, ("Origin", "https://evil.example")]));
        assert!(!may("POST", &[LOGIN, HOST, ("Origin", "null")]));
    }

    #[test]
    fn reads_what_tailscale_says() {
        let status = r#"{"Version": "1", "Self": {"UserID": 7, "DNSName": "pc.example.ts.net."},
            "User": {"7": {"ID": 7, "LoginName": "me@example.com"}, "8": {"LoginName": "friend@example.com"}}}"#;
        let expected = Owner { login: "me@example.com".into(), host: "pc.example.ts.net".into() };
        assert_eq!(owner(status), Some(expected));
        // Signed out.
        assert_eq!(owner(r#"{"Self": {"UserID": 0, "DNSName": ""}, "User": {}}"#), None);
        assert_eq!(owner(r#"{"Self": {"UserID": 0, "DNSName": ""}, "User": null}"#), None);
        assert_eq!(owner(""), None);
    }

    #[test]
    fn does_not_ask_tailscale_for_strangers() {
        let access = Access::default();
        assert_eq!(access.refuse(&Request::with("GET", "/", &[HOST])).map(|r| r.status), Some(403));
        assert_eq!(*access.0.lock().unwrap(), None);
    }
}
