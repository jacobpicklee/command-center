//! A web socket client, only as much as a program on this PC needs (RFC 6455).

use std::fmt;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::os::windows::io::AsRawSocket;
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Security::Cryptography::{
    BCRYPT_SHA1_ALG_HANDLE, BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, BCryptHash,
};
use windows::Win32::System::IO::CancelIoEx;

const MOST: usize = 1024 * 1024;
/// Of the server's answer to the handshake.
const MOST_HEAD: u64 = 8 * 1024;

const CONTINUED: u8 = 0;
const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    /// The other side does not follow the protocol, and how.
    Broken(&'static str),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Error {
        Error::Io(e)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::Broken(how) => write!(f, "{how}"),
        }
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    Text(String),
    /// Has to be answered with [`Writer::pong`].
    Ping(Vec<u8>),
    Closed,
}

pub struct Reader {
    stream: BufReader<TcpStream>,
    /// A message that came in pieces, up to now, and whether it is text.
    partial: Option<(Vec<u8>, bool)>,
}

pub struct Writer(TcpStream);

/// Ends a connection, also under somebody who is blocked reading from it.
pub fn hang_up(stream: &TcpStream) {
    // From here on reading returns at once, but Windows leaves a read that has begun waiting for the other side.
    let _ = stream.shutdown(Shutdown::Both);
    let _ = unsafe { CancelIoEx(HANDLE(stream.as_raw_socket() as _), None) };
}

/// Turns a fresh connection into a web socket. Set the read timeout of `stream` before.
pub fn handshake(stream: TcpStream, address: SocketAddr) -> Result<(Reader, Writer)> {
    let mut writer = stream.try_clone()?;
    let key = base64(&random::<16>()?);
    write!(
        writer,
        "GET / HTTP/1.1\r\nHost: {address}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
    )?;
    let mut stream = BufReader::new(stream);
    check_answer(&read_head(&mut stream)?, &accept_for(&key)?)?;
    Ok((Reader { stream, partial: None }, Writer(writer)))
}

fn read_head(stream: &mut impl BufRead) -> Result<String> {
    let mut head = Vec::new();
    let mut stream = stream.take(MOST_HEAD);
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read_until(b'\n', &mut head)? == 0 {
            return Err(Error::Broken("the answer to the handshake does not end"));
        }
    }
    String::from_utf8(head).map_err(|_| Error::Broken("the answer to the handshake is not text"))
}

fn check_answer(head: &str, accept: &str) -> Result<()> {
    let mut lines = head.split("\r\n");
    if !lines.next().is_some_and(|l| l.starts_with("HTTP/1.1 101 ") || l == "HTTP/1.1 101") {
        return Err(Error::Broken("not a web socket server"));
    }
    let (mut upgrade, mut connection, mut accepted) = (false, false, false);
    for (name, value) in lines.filter_map(|l| l.split_once(':')) {
        let value = value.trim();
        match name.to_ascii_lowercase().as_str() {
            "upgrade" => upgrade = value.eq_ignore_ascii_case("websocket"),
            "connection" => connection = value.split(',').any(|v| v.trim().eq_ignore_ascii_case("upgrade")),
            "sec-websocket-accept" => accepted = value == accept,
            "sec-websocket-extensions" | "sec-websocket-protocol" if !value.is_empty() => {
                return Err(Error::Broken("the server wants something nobody asked for"));
            }
            _ => {}
        }
    }
    if upgrade && connection && accepted { Ok(()) } else { Err(Error::Broken("the handshake has a wrong answer")) }
}

impl Reader {
    /// How long to wait for the other side. Windows keeps this per handle: setting it on a clone does nothing here.
    pub fn set_patience(&self, limit: Option<Duration>) -> io::Result<()> {
        self.stream.get_ref().set_read_timeout(limit)
    }

    /// Blocks until there is something to act on.
    pub fn next(&mut self) -> Result<Incoming> {
        loop {
            let (last, kind, payload) = self.frame()?;
            match (kind, last, self.partial.take()) {
                (CLOSE, _, _) => return Ok(Incoming::Closed),
                // These may come between the pieces of a message.
                (PING | PONG, _, partial) => {
                    self.partial = partial;
                    if kind == PING {
                        return Ok(Incoming::Ping(payload));
                    }
                }
                (TEXT, true, None) => return text(payload),
                (BINARY, true, None) => {}
                (TEXT | BINARY, false, None) => self.partial = Some((payload, kind == TEXT)),
                (CONTINUED, _, Some((mut whole, is_text))) => {
                    whole.extend(payload);
                    if !last {
                        self.partial = Some((whole, is_text));
                    } else if is_text {
                        return text(whole);
                    }
                }
                _ => return Err(Error::Broken("the pieces of a message are out of order")),
            }
        }
    }

    fn frame(&mut self) -> Result<(bool, u8, Vec<u8>)> {
        let [first, second] = self.bytes()?;
        let (last, kind) = (first & 0x80 != 0, first & 0x0F);
        if first & 0x70 != 0 {
            return Err(Error::Broken("unknown flags in a frame"));
        }
        if !matches!(kind, CONTINUED | TEXT | BINARY | CLOSE | PING | PONG) {
            return Err(Error::Broken("unknown kind of frame"));
        }
        if second & 0x80 != 0 {
            return Err(Error::Broken("a server must not mask"));
        }
        if kind >= CLOSE && (!last || second > 125) {
            return Err(Error::Broken("a control frame is too long or in pieces"));
        }
        let length = match second {
            126 => u64::from(u16::from_be_bytes(self.bytes()?)),
            127 => u64::from_be_bytes(self.bytes()?),
            short => u64::from(short),
        };
        let before = self.partial.as_ref().map_or(0, |(whole, _)| whole.len()) as u64;
        // Checked before there is any memory for it.
        if length.saturating_add(before) > MOST as u64 {
            return Err(Error::Broken("a message is too long"));
        }
        let mut payload = vec![0; length as usize];
        self.stream.read_exact(&mut payload)?;
        Ok((last, kind, payload))
    }

    fn bytes<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut bytes = [0; N];
        self.stream.read_exact(&mut bytes)?;
        Ok(bytes)
    }
}

fn text(bytes: Vec<u8>) -> Result<Incoming> {
    String::from_utf8(bytes).map(Incoming::Text).map_err(|_| Error::Broken("a message is not text"))
}

impl Writer {
    /// The same for sending.
    pub fn set_patience(&self, limit: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(limit)
    }

    pub fn text(&mut self, text: &str) -> Result<()> {
        self.frame(TEXT, text.as_bytes())
    }

    pub fn pong(&mut self, payload: &[u8]) -> Result<()> {
        self.frame(PONG, payload)
    }

    fn frame(&mut self, kind: u8, payload: &[u8]) -> Result<()> {
        let mask = random::<4>()?;
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | kind);
        match payload.len() {
            n @ 0..=125 => frame.push(0x80 | n as u8),
            n @ 126..=0xFFFF => {
                frame.push(0x80 | 126);
                frame.extend((n as u16).to_be_bytes());
            }
            n => {
                frame.push(0x80 | 127);
                frame.extend((n as u64).to_be_bytes());
            }
        }
        frame.extend(mask);
        frame.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
        self.0.write_all(&frame)?;
        Ok(())
    }
}

impl Drop for Writer {
    /// Says goodbye, so that the other side need not guess.
    fn drop(&mut self) {
        let _ = self.frame(CLOSE, &1000u16.to_be_bytes());
    }
}

/// What a server has to answer to `key`.
pub(crate) fn accept_for(key: &str) -> Result<String> {
    let text = format!("{key}258EAFA5-E914-47DA-95CA-C5AB0DC85B11");
    let mut hash = [0; 20];
    let status = unsafe { BCryptHash(BCRYPT_SHA1_ALG_HANDLE, None, text.as_bytes(), &mut hash) };
    status.ok().map_err(|_| Error::Broken("Windows cannot calculate SHA-1"))?;
    Ok(base64(&hash))
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut bytes = [0; N];
    let status = unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    status.ok().map_err(|_| Error::Broken("Windows has no random numbers"))?;
    Ok(bytes)
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for three in bytes.chunks(3) {
        let n = three.iter().fold(0u32, |n, &b| n << 8 | u32::from(b)) << (8 * (3 - three.len()));
        for i in 0..4 {
            let letter = LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char;
            out.push(if i <= three.len() { letter } else { '=' });
        }
    }
    out
}

#[cfg(test)]
#[path = "socket_tests.rs"]
mod tests;
