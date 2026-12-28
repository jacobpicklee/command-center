//! As much of HTTP as one small page needs. Every connection carries one request.

use std::io::{self, Read, Write};
use std::time::Instant;

/// Request line and headers. Tailscale and a browser together send about 1 KB.
const MOST_HEAD: usize = 16 * 1024;
const MOST_BODY: usize = 4 * 1024;

#[derive(Debug, Default, PartialEq)]
pub struct Request {
    pub method: String,
    pub path: String,
    headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Request {
    /// `None` also if it is there twice, as nobody can say which one counts.
    pub fn header(&self, name: &str) -> Option<&str> {
        let mut found = self.headers.iter().filter(|(n, _)| n.eq_ignore_ascii_case(name));
        let (_, value) = found.next()?;
        found.next().is_none().then_some(value)
    }

    #[cfg(test)]
    pub fn with(method: &str, path: &str, headers: &[(&str, &str)]) -> Request {
        let headers = headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        Request { method: method.into(), path: path.into(), headers, body: Vec::new() }
    }
}

/// `None` for anything that is no plain request, is too long or is not there by `until`.
pub fn read(from: &mut impl Read, until: Instant) -> Option<Request> {
    let mut data = Vec::new();
    let head = loop {
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break end;
        }
        if data.len() > MOST_HEAD {
            return None;
        }
        more(from, &mut data, until)?;
    };
    let mut request = parse(std::str::from_utf8(data.get(..head)?).ok()?)?;
    // Without this a body in pieces would look like none.
    if request.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("transfer-encoding")) {
        return None;
    }
    let length = match request.headers.iter().any(|(n, _)| n.eq_ignore_ascii_case("content-length")) {
        true => request.header("content-length")?.parse().ok().filter(|l| *l <= MOST_BODY)?,
        false => 0,
    };
    let mut body = data.split_off(head + 4);
    while body.len() < length {
        more(from, &mut body, until)?;
    }
    body.truncate(length);
    request.body = body;
    Some(request)
}

fn more(from: &mut impl Read, data: &mut Vec<u8>, until: Instant) -> Option<()> {
    let mut buffer = [0; 2048];
    let n = from.read(&mut buffer).ok().filter(|n| *n > 0 && Instant::now() < until)?;
    data.extend_from_slice(buffer.get(..n)?);
    Some(())
}

fn parse(head: &str) -> Option<Request> {
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let (method, path, version) = (first.next()?, first.next()?, first.next()?);
    if first.next().is_some() || !version.starts_with("HTTP/1.") || !path.starts_with('/') {
        return None;
    }
    let headers = lines.map(|line| {
        let (name, value) = line.split_once(':')?;
        // Spaces around a name are how some smuggle a second header past others.
        let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_graphic());
        plain.then(|| (name.to_string(), value.trim().to_string()))
    });
    Some(Request {
        method: method.into(),
        path: path.split('?').next()?.into(),
        headers: headers.collect::<Option<_>>()?,
        body: Vec::new(),
    })
}

#[derive(Debug, PartialEq)]
pub struct Response {
    pub status: u16,
    pub kind: &'static str,
    pub body: Vec<u8>,
}

impl Response {
    pub fn ok(kind: &'static str, body: impl Into<Vec<u8>>) -> Response {
        Response { status: 200, kind, body: body.into() }
    }

    /// `why` is for the person at the phone.
    pub fn error(status: u16, why: &str) -> Response {
        Response { status, kind: "text/plain; charset=utf-8", body: why.into() }
    }

    pub fn write(&self, to: &mut impl Write) -> io::Result<()> {
        let Response { status, kind, body } = self;
        // No other site may put the page into a frame and lead a finger to a button.
        let head = format!(
            "HTTP/1.1 {status} \r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\
             Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: same-origin\r\n\
             Content-Security-Policy: default-src 'self'; base-uri 'none'; form-action 'none'; \
             frame-ancestors 'none'\r\n\r\n",
            body.len()
        );
        to.write_all(&[head.as_bytes(), body].concat())?;
        to.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// Comes one byte at a time, as a network may do it.
    struct Slow<'a>(&'a [u8]);

    impl Read for Slow<'_> {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let Some((first, rest)) = self.0.split_first() else { return Ok(0) };
            buffer[0] = *first;
            self.0 = rest;
            Ok(1)
        }
    }

    fn of(text: &str) -> Option<Request> {
        let until = Instant::now() + Duration::from_secs(5);
        let whole = read(&mut text.as_bytes(), until);
        assert_eq!(whole, read(&mut Slow(text.as_bytes()), until));
        whole
    }

    #[test]
    fn reads_requests() {
        let r = of("GET /style.css?v=2 HTTP/1.1\r\nHost: pc\r\nX-Two: a\r\nx-two: b\r\n\r\n").unwrap();
        assert_eq!((r.method.as_str(), r.path.as_str()), ("GET", "/style.css"));
        assert_eq!((r.header("host"), r.header("X-Two"), r.header("no")), (Some("pc"), None, None));
        let r = of("POST /do HTTP/1.1\r\nContent-Length: 4\r\n\r\n{}{}and more").unwrap();
        assert_eq!(r.body, b"{}{}");
    }

    #[test]
    fn refuses_what_is_odd_or_too_long() {
        let long = format!("GET / HTTP/1.1\r\nA: {}\r\n\r\n", "a".repeat(20_000));
        for text in [
            "",
            "GET / HTTP/1.1\r\nHost: pc\r\n",
            "GET /\r\n\r\n",
            "GET http://other/ HTTP/1.1\r\n\r\n",
            "GET / HTTP/2\r\n\r\n",
            "GET / a HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.1\r\nHost : pc\r\n\r\n",
            "GET / HTTP/1.1\r\nno colon\r\n\r\n",
            "POST / HTTP/1.1\r\nContent-Length: 5\r\n\r\n1234",
            "POST / HTTP/1.1\r\nContent-Length: 5000\r\n\r\n",
            "POST / HTTP/1.1\r\nContent-Length: -1\r\n\r\n",
            "POST / HTTP/1.1\r\nContent-Length: 1\r\nContent-Length: 2\r\n\r\n12",
            "POST / HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n0\r\n\r\n",
            &long,
        ] {
            assert_eq!(of(text), None, "{}", text.get(..60).unwrap_or(text));
        }
    }

    #[test]
    fn gives_up_when_the_time_is_over() {
        assert_eq!(read(&mut "GET / HTTP/1.1\r\n\r\n".as_bytes(), Instant::now() - Duration::from_millis(1)), None);
    }
}
