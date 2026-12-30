//! The user signs in on Spotify's own page in the browser. That sends the browser back to an address on this PC, where
//! we wait for it.

use crate::account::Servers;
use crate::auth::{self, Proof, base64url, escape, plain};
use crate::{Account, Error, Result, random, store};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// What the user's app at Spotify has to allow.
pub const REDIRECT: &str = "http://127.0.0.1:8989/login";
const PORT: u16 = 8989;
const PATH: &str = "/login";
/// What we ask the user for: reading playlists and liked songs, liking, and starting songs on their devices.
const SCOPES: &str = "playlist-read-private playlist-read-collaborative user-library-read user-library-modify \
                      user-read-playback-state user-modify-playback-state";
/// Browsers open connections ahead of time and say nothing on them.
const PATIENCE: Duration = Duration::from_secs(2);

pub struct SignIn {
    listener: TcpListener,
    address: SocketAddr,
    client_id: String,
    place: String,
    servers: Servers,
    proof: Proof,
    /// Comes back with the browser. Anything without it is not from our page.
    state: String,
    stop: Arc<AtomicBool>,
}

/// Ends the wait of [`SignIn::finish`].
pub struct Stop(SocketAddr, Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        self.1.store(true, Ordering::SeqCst);
        // Wakes the thread that waits.
        let _ = TcpStream::connect_timeout(&self.0, Duration::from_millis(200));
    }
}

/// What a request for a page brought.
#[derive(Debug, PartialEq, Eq)]
enum Brought {
    Code(String),
    Refused(String),
    Nothing,
}

impl SignIn {
    /// Starts to listen. `client_id` is that of the user's own app at Spotify.
    pub fn new(client_id: &str) -> Result<SignIn> {
        SignIn::with(client_id, store::place(client_id), Servers::default(), PORT)
    }

    pub(crate) fn with(client_id: &str, place: String, servers: Servers, port: u16) -> Result<SignIn> {
        if client_id.len() != 32 || !client_id.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return Err(Error::Windows("A Client ID has 32 letters and digits".into()));
        }
        // Spotify takes any port on this PC if the path is right, in case another program has ours.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))
            .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))
            .map_err(|e| Error::Windows(e.to_string()))?;
        Ok(SignIn {
            address: listener.local_addr().map_err(|e| Error::Windows(e.to_string()))?,
            listener,
            client_id: client_id.into(),
            place,
            servers,
            proof: Proof::new()?,
            state: base64url(&random::bytes::<24>()?),
            stop: Arc::default(),
        })
    }

    pub fn stop(&self) -> Stop {
        Stop(self.address, self.stop.clone())
    }

    fn redirect(&self) -> String {
        format!("http://{}{PATH}", self.address)
    }

    /// The page to open in the browser.
    pub fn url(&self) -> Result<String> {
        Ok(format!(
            "{}/authorize?response_type=code&client_id={}&scope={}&code_challenge_method=S256&code_challenge={}\
             &redirect_uri={}&state={}",
            self.servers.accounts,
            self.client_id,
            escape(SCOPES),
            self.proof.challenge()?,
            escape(&self.redirect()),
            self.state,
        ))
    }

    /// Waits for the browser, however long that takes.
    pub fn finish(self) -> Result<Account> {
        loop {
            let (mut stream, _) = self.listener.accept().map_err(|e| Error::Windows(e.to_string()))?;
            if self.stop.load(Ordering::SeqCst) {
                return Err(Error::Cancelled);
            }
            let Some(path) = asked_for(&mut stream) else { continue };
            match brought(&path, &self.state) {
                Brought::Nothing => answer(&mut stream, "404 Not Found", "There is nothing here."),
                Brought::Refused(why) => {
                    answer(&mut stream, "200 OK", "Not signed in. You can close this page.");
                    return Err(Error::Refused(403, why));
                }
                Brought::Code(code) => {
                    let redirect = self.redirect();
                    let tokens = auth::exchange(&self.servers.accounts, &self.client_id, &code, &redirect, &self.proof);
                    let text = match &tokens {
                        Ok(_) => "Signed in. You can close this page and open your playlists in command-center.",
                        Err(_) => "That did not work. The Music page in command-center says why.",
                    };
                    answer(&mut stream, "200 OK", text);
                    let account = Account::with(&self.client_id, self.place, self.servers, tokens?);
                    account.keep();
                    return Ok(account);
                }
            }
        }
    }
}

/// The path with its query, once the whole head of the request is here.
fn asked_for(stream: &mut TcpStream) -> Option<String> {
    let until = Instant::now() + PATIENCE;
    let (mut head, mut piece) = (Vec::new(), [0u8; 2048]);
    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() || head.len() > 32 * 1024 {
            return None;
        }
        stream.set_read_timeout(Some(left)).ok()?;
        match stream.read(&mut piece) {
            Ok(n) if n > 0 => head.extend_from_slice(&piece[..n]),
            _ => return None,
        }
    }
    let head = String::from_utf8_lossy(&head);
    let mut words = head.lines().next()?.split(' ');
    (words.next()? == "GET").then_some(())?;
    words.next().map(str::to_owned)
}

fn brought(path: &str, state: &str) -> Brought {
    let Some(query) = path.strip_prefix(PATH).and_then(|rest| rest.strip_prefix('?')) else { return Brought::Nothing };
    let value = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == name).map(|p| p.1);
    if value("state") != Some(state) {
        return Brought::Nothing;
    }
    match (value("code"), value("error")) {
        (Some(code), _) if plain(code) => Brought::Code(code.into()),
        (_, Some("access_denied")) => Brought::Refused("you did not allow it".into()),
        (_, Some(why)) if plain(why) => Brought::Refused(why.chars().take(100).collect()),
        _ => Brought::Nothing,
    }
}

fn answer(stream: &mut TcpStream, status: &str, text: &str) {
    let page = format!(
        "<!doctype html><meta charset=utf-8><title>command-center</title>\
         <body style=\"font:18px sans-serif;margin:20vh auto;max-width:30em;text-align:center\">{text}"
    );
    let head = "Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer";
    let _ = stream.set_write_timeout(Some(PATIENCE));
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\n{head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{page}",
        page.len()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_our_own_page_brings_a_code() {
        assert_eq!(brought("/login?code=AQ-b_1&state=s", "s"), Brought::Code("AQ-b_1".into()));
        assert_eq!(brought("/login?error=access_denied&state=s", "s"), Brought::Refused("you did not allow it".into()));
        for path in
            ["/", "/favicon.ico", "/login", "/login?code=a", "/login?code=a&state=t", "/login?code=a%0d&state=s"]
        {
            assert_eq!(brought(path, "s"), Brought::Nothing, "{path}");
        }
    }
}
