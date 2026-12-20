//! A download that survives a cut connection.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Networking::WinHttp::{
    ERROR_WINHTTP_CANNOT_CONNECT, ERROR_WINHTTP_INVALID_SERVER_RESPONSE, ERROR_WINHTTP_NAME_NOT_RESOLVED,
};

use crate::address::Address;
use crate::winhttp::{Ask, Failure, Limit, Request, Session};
use crate::{Error, Result};

const PIECE: usize = 64 * 1024;
/// In a row, without a single byte in between.
const RETRIES: u32 = 3;
const FIRST_PAUSE: Duration = Duration::from_millis(500);

type Sink<'a> = &'a mut dyn FnMut(&[u8]) -> std::result::Result<(), String>;

/// What tells one version of a file from another.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Version {
    length: Option<u64>,
    etag: Option<String>,
    modified: Option<String>,
}

impl Version {
    fn of(request: &Request, length: Option<u64>) -> Version {
        Version { length, etag: request.header("ETag"), modified: request.header("Last-Modified") }
    }

    /// For `If-Range`, which does not take weak tags.
    fn mark(&self) -> Option<&str> {
        self.etag.as_deref().filter(|tag| tag.starts_with('"')).or(self.modified.as_deref())
    }

    /// Without a tag or a date, nothing says that the rest belongs to the beginning we have.
    fn can_go_on(&self) -> bool {
        self.etag.is_some() || self.modified.is_some()
    }

    /// Servers may leave out what they said before, but must not say anything else.
    fn matches(&self, rest: &Version) -> bool {
        fn same<T: PartialEq>(a: &Option<T>, b: &Option<T>) -> bool {
            a.is_none() || b.is_none() || a == b
        }
        same(&self.length, &rest.length) && same(&self.etag, &rest.etag) && same(&self.modified, &rest.modified)
    }
}

enum End {
    Cut(Failure),
    Final(Error),
}

impl From<Error> for End {
    fn from(error: Error) -> End {
        End::Final(error)
    }
}

struct Download<'a> {
    session: &'a Session,
    address: &'a Address,
    patience: Duration,
    stop: &'a AtomicBool,
    sink: Sink<'a>,
    /// How many bytes `sink` has.
    at: u64,
    version: Version,
}

pub fn run(session: &Session, address: &Address, patience: Duration, stop: &AtomicBool, sink: Sink) -> Result<()> {
    let mut download = Download { session, address, patience, stop, sink, at: 0, version: Version::default() };
    let mut retries = 0;
    loop {
        let before = download.at;
        let end = download.attempt();
        // Whatever else went wrong, nobody wants to know any more.
        if end.is_err() {
            download.check_stop()?;
        }
        let failure = match end {
            Ok(()) => return Ok(()),
            Err(End::Final(error)) => return Err(error),
            Err(End::Cut(failure)) => failure,
        };
        if download.at > before {
            retries = 0;
        }
        if retries == RETRIES || (download.at > 0 && !download.version.can_go_on()) {
            return Err(failure.into());
        }
        pause(FIRST_PAUSE * 2u32.pow(retries), stop)?;
        retries += 1;
    }
}

impl Download<'_> {
    /// One connection, from where the last one ended.
    fn attempt(&mut self) -> std::result::Result<(), End> {
        self.check_stop()?;
        let start = self.at;
        let mut request = self.send().map_err(|failure| self.unanswered(failure))?;
        self.check_answer(&request)?;
        while self.version.length != Some(self.at) {
            // A new connection is cheap, so do not wait as long for one that worked and has gone silent.
            let patience = if self.at > start { self.patience / 2 } else { self.patience };
            let piece = match request.read(self.limit(patience)) {
                Err(Failure::TIMEOUT) if self.at == start => return Err(End::Final(Failure::TIMEOUT.into())),
                piece => piece.map_err(End::Cut)?,
            };
            self.check_stop()?;
            if piece.is_empty() {
                // Without a length, the end is wherever the server says it is.
                return if self.version.length.is_none() { Ok(()) } else { Err(End::Cut(Failure::CUT)) };
            }
            (self.sink)(piece).map_err(Error::Refused)?;
            self.at += piece.len() as u64;
        }
        Ok(())
    }

    fn limit(&self, patience: Duration) -> Limit<'_> {
        Limit { until: Instant::now() + patience, stop: Some(self.stop) }
    }

    fn send(&self) -> std::result::Result<Request, Failure> {
        let range = format!("bytes={}-", self.at);
        let mut headers = Vec::new();
        if self.at > 0 {
            headers.push(("Range", range.as_str()));
            headers.extend(self.version.mark().map(|mark| ("If-Range", mark)));
        }
        let ask = Ask { method: "GET", address: self.address, headers: &headers, body: &[], piece: PIECE };
        Request::send(self.session, &ask, self.limit(self.patience))
    }

    /// A timeout is final here: the server had its time. So are wrong certificates and the like. Being offline is only
    /// worth another try when it worked a moment ago.
    fn unanswered(&self, failure: Failure) -> End {
        let cut = match failure.0 {
            ERROR_WINHTTP_INVALID_SERVER_RESPONSE => true,
            ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_NAME_NOT_RESOLVED => self.at > 0,
            _ => failure == Failure::CUT,
        };
        if cut { End::Cut(failure) } else { End::Final(failure.into()) }
    }

    fn check_answer(&mut self, request: &Request) -> Result<()> {
        let status = request.status()?;
        if self.at == 0 {
            if status != 200 {
                return Err(Error::Status(status));
            }
            self.version = Version::of(request, request.length());
            return Ok(());
        }
        match status {
            206 => {
                let range = request.header("Content-Range").and_then(|range| content_range(&range));
                let (from, length) = range.ok_or_else(cannot_go_on)?;
                let known = self.version.length.or(length);
                // Without any length, a part that ends early would pass for the whole rest.
                if from != self.at || known.is_none() || !self.version.matches(&Version::of(request, length)) {
                    return Err(cannot_go_on());
                }
                self.version.length = known;
                Ok(())
            }
            // The whole file from the start, or nothing there: it changed, or the server cannot send parts.
            200 | 416 => Err(cannot_go_on()),
            _ => Err(Error::Status(status)),
        }
    }

    fn check_stop(&self) -> Result<()> {
        if self.stop.load(Ordering::Relaxed) { Err(Error::Stopped) } else { Ok(()) }
    }
}

fn cannot_go_on() -> Error {
    Error::Offline("it was cut, and the server cannot go on with the same file".into())
}

/// `bytes 100-199/200` gives 100 and 200. The length can be `*`.
fn content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let (range, length) = value.trim().strip_prefix("bytes ")?.split_once('/')?;
    let from = range.split_once('-')?.0.trim().parse().ok()?;
    match length.trim() {
        "*" => Some((from, None)),
        length => Some((from, Some(length.parse().ok()?))),
    }
}

fn pause(time: Duration, stop: &AtomicBool) -> Result<()> {
    let end = Instant::now() + time;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Err(Error::Stopped);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_ranges() {
        assert_eq!(content_range("bytes 100-199/200"), Some((100, Some(200))));
        assert_eq!(content_range("bytes 100-199/*"), Some((100, None)));
        for bad in ["", "bytes", "bytes */200", "bytes -1-2/3", "items 1-2/3", "bytes 1-2", "bytes 1-2/x"] {
            assert_eq!(content_range(bad), None, "{bad}");
        }
    }

    #[test]
    fn versions() {
        let version = |length, etag: &str, modified: &str| {
            let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
            Version { length, etag: some(etag), modified: some(modified) }
        };
        let first = version(Some(9), "\"a\"", "Monday");
        assert_eq!(first.mark(), Some("\"a\""));
        assert!(first.matches(&first) && first.matches(&version(None, "", "")));
        assert!(!first.matches(&version(Some(8), "\"a\"", "Monday")));
        assert!(!first.matches(&version(Some(9), "\"b\"", "")));
        assert!(!first.matches(&version(Some(9), "", "Tuesday")));
        let weak = version(None, "W/\"a\"", "");
        assert!(weak.can_go_on() && weak.mark().is_none());
        assert!(!version(Some(9), "", "").can_go_on());
    }
}
