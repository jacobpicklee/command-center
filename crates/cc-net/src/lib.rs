//! HTTPS through WinHTTP, so Windows does the encryption, certificates and proxies. Every call blocks: use it on a
//! worker or on a service's own thread.

mod address;
mod download;
mod winhttp;

use std::fmt;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use address::Address;
use winhttp::{Ask, Failure, Limit, Request, Session};

pub type Result<T> = std::result::Result<T, Error>;

/// `Display` gives a sentence to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// There is no connection, or it was cut. Says what Windows calls it.
    Offline(String),
    /// The server answered a download with this status.
    Status(u16),
    /// The answer is longer than the caller allowed.
    TooLong,
    /// `stop` was set during a download.
    Stopped,
    /// The one who received a download gave up, and why.
    Refused(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Offline(why) => write!(f, "No connection: {why}"),
            Error::Status(status) => write!(f, "The server answered with error {status}"),
            Error::TooLong => write!(f, "The server sent more than expected"),
            Error::Stopped => write!(f, "Stopped"),
            Error::Refused(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

/// Any status, because services put their own errors into the body.
#[derive(Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// How long a server may take until its headers are there, and how long it may stay silent after that.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long `get`, `post`, `put` and `delete` may take in all, against a server that sends one byte now and then.
const WHOLE: Duration = Duration::from_secs(60);

/// Connections to servers, kept open between calls. Make one for a job and drop it after: it costs memory.
/// Any number of threads can use it at once.
///
/// Addresses are `https://`, or `http://` on this PC. Redirects are not followed, and nothing is decompressed.
pub struct Client {
    session: Session,
    patience: Duration,
    whole: Duration,
}

/// Name and value.
pub type Header<'a> = (&'a str, &'a str);

impl Client {
    pub fn new() -> Result<Client> {
        Client::with_patience(PATIENCE, WHOLE)
    }

    fn with_patience(patience: Duration, whole: Duration) -> Result<Client> {
        Ok(Client { session: Session::open()?, patience, whole })
    }

    /// At most `most` bytes of body.
    pub fn get(&self, url: &str, headers: &[Header], most: usize) -> Result<Response> {
        self.call("GET", url, headers, &[], most)
    }

    pub fn post(&self, url: &str, headers: &[Header], body: &[u8], most: usize) -> Result<Response> {
        self.call("POST", url, headers, body, most)
    }

    pub fn put(&self, url: &str, headers: &[Header], body: &[u8], most: usize) -> Result<Response> {
        self.call("PUT", url, headers, body, most)
    }

    pub fn delete(&self, url: &str, headers: &[Header], most: usize) -> Result<Response> {
        self.call("DELETE", url, headers, &[], most)
    }

    /// How long a download would be, without fetching it.
    pub fn size(&self, url: &str) -> Result<u64> {
        let address = Address::parse(url)?;
        let ask = Ask { method: "HEAD", address: &address, headers: &[], body: &[], piece: 0 };
        let request = Request::send(&self.session, &ask, self.limit(Instant::now()))?;
        match request.status()? {
            200 => {
                request.length().ok_or_else(|| Error::Offline("the server does not say how long the file is".into()))
            }
            status => Err(Error::Status(status)),
        }
    }

    /// Where a redirect leads. The caller decides whether to go there. `None` if the file is right here.
    pub fn moved_to(&self, url: &str) -> Result<Option<String>> {
        let address = Address::parse(url)?;
        let ask = Ask { method: "HEAD", address: &address, headers: &[], body: &[], piece: 0 };
        let request = Request::send(&self.session, &ask, self.limit(Instant::now()))?;
        match request.status()? {
            200 => Ok(None),
            status @ (301 | 302 | 303 | 307 | 308) => request.header("Location").map(Some).ok_or(Error::Status(status)),
            status => Err(Error::Status(status)),
        }
    }

    /// Hands the body to `sink` piece by piece, in no more than 64 KB of memory. If the connection is cut, it goes on
    /// from there, so `sink` never sees a byte twice. It stops soon after `stop` is set: at the next piece, or
    /// within a fraction of a second if the server is silent.
    ///
    /// After an error `sink` may have seen the beginning of the file. Trying again starts over.
    pub fn download(
        &self,
        url: &str,
        stop: &AtomicBool,
        sink: &mut dyn FnMut(&[u8]) -> std::result::Result<(), String>,
    ) -> Result<()> {
        download::run(&self.session, &Address::parse(url)?, self.patience, stop, sink)
    }

    fn call(&self, method: &str, url: &str, headers: &[Header], body: &[u8], most: usize) -> Result<Response> {
        let started = Instant::now();
        let address = Address::parse(url)?;
        let ask = Ask { method, address: &address, headers, body, piece: 16 * 1024 };
        let mut request = Request::send(&self.session, &ask, self.limit(started))?;
        let status = request.status()?;
        let length = request.length();
        if length.is_some_and(|length| length > most as u64) {
            return Err(Error::TooLong);
        }
        let mut body = Vec::with_capacity(length.unwrap_or(0) as usize);
        loop {
            let piece = request.read(self.limit(started))?;
            if piece.is_empty() {
                break;
            }
            if piece.len() > most - body.len() {
                return Err(Error::TooLong);
            }
            body.extend_from_slice(piece);
        }
        if length.is_some_and(|length| length != body.len() as u64) {
            return Err(Failure::CUT.into());
        }
        Ok(Response { status, body })
    }

    /// For the next step of a call that began at `started`.
    fn limit(&self, started: Instant) -> Limit<'static> {
        Limit { until: (Instant::now() + self.patience).min(started + self.whole), stop: None }
    }
}

#[cfg(test)]
#[allow(dead_code)]
mod server;
#[cfg(test)]
mod tests;
