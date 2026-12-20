//! HTTPS through WinHTTP, so Windows does the encryption, certificates and proxies. Every call blocks: use it on a
//! worker or on a service's own thread.

use std::fmt;
use std::sync::atomic::AtomicBool;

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

/// Connections to servers, kept open between calls. Make one for a job and drop it after: it costs memory.
/// Any number of threads can use it at once.
pub struct Client {}

/// Name and value.
pub type Header<'a> = (&'a str, &'a str);

impl Client {
    pub fn new() -> Result<Client> {
        Err(Error::Offline("not written yet".into()))
    }

    /// At most `most` bytes of body.
    pub fn get(&self, _url: &str, _headers: &[Header], _most: usize) -> Result<Response> {
        Err(Error::Offline("not written yet".into()))
    }

    pub fn post(&self, _url: &str, _headers: &[Header], _body: &[u8], _most: usize) -> Result<Response> {
        Err(Error::Offline("not written yet".into()))
    }

    /// How long a download would be, without fetching it.
    pub fn size(&self, _url: &str) -> Result<u64> {
        Err(Error::Offline("not written yet".into()))
    }

    /// Hands the body to `sink` piece by piece, in no more than 64 KB of memory. If the connection is cut, it goes on
    /// from there, so `sink` never sees a byte twice. It stops soon after `stop` is set.
    pub fn download(
        &self,
        _url: &str,
        _stop: &AtomicBool,
        _sink: &mut dyn FnMut(&[u8]) -> std::result::Result<(), String>,
    ) -> Result<()> {
        Err(Error::Offline("not written yet".into()))
    }
}
