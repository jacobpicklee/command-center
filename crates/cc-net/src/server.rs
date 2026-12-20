//! A small web server on a loopback port, for tests and for `examples/memory.rs`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

#[derive(Clone, Debug, Default)]
pub struct Asked {
    pub method: String,
    pub path: String,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Asked {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|h| h.0 == name).map(|h| h.1.as_str())
    }

    /// Where the wanted part starts.
    pub fn from(&self) -> Option<usize> {
        self.header("range")?.strip_prefix("bytes=")?.strip_suffix('-')?.parse().ok()
    }
}

#[derive(Default)]
struct Seen {
    asked: Mutex<Vec<Asked>>,
    connections: AtomicUsize,
    stop: AtomicBool,
}

pub struct Server {
    address: SocketAddr,
    seen: Arc<Seen>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// `answer` writes the whole answer. The connection stays open if it returns true.
    pub fn start(answer: impl Fn(&Asked, &mut TcpStream) -> bool + Send + Sync + 'static) -> Server {
        Server::at("127.0.0.1", answer).unwrap()
    }

    /// On another address of this PC, if it has that one.
    pub fn at(
        host: &str,
        answer: impl Fn(&Asked, &mut TcpStream) -> bool + Send + Sync + 'static,
    ) -> std::io::Result<Server> {
        let listener = TcpListener::bind(format!("{host}:0"))?;
        let address = listener.local_addr().unwrap();
        let (seen, answer) = (Arc::new(Seen::default()), Arc::new(answer));
        let shared = seen.clone();
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if shared.stop.load(Ordering::SeqCst) {
                    return;
                }
                shared.connections.fetch_add(1, Ordering::SeqCst);
                let (shared, answer) = (shared.clone(), answer.clone());
                std::thread::spawn(move || {
                    let mut out = stream.try_clone().unwrap();
                    let mut reader = BufReader::new(stream);
                    while let Some(asked) = read(&mut reader) {
                        shared.asked.lock().unwrap().push(asked.clone());
                        if !answer(&asked, &mut out) {
                            return;
                        }
                    }
                });
            }
        });
        Ok(Server { address, seen, thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    pub fn url(&self, path: &str) -> String {
        format!("http://{}{path}", self.address)
    }

    pub fn asked(&self) -> Vec<Asked> {
        self.seen.asked.lock().unwrap().clone()
    }

    /// Frees the list of what was asked.
    pub fn forget(&self) {
        *self.seen.asked.lock().unwrap() = Vec::new();
    }

    pub fn connections(&self) -> usize {
        self.seen.connections.load(Ordering::SeqCst)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.seen.stop.store(true, Ordering::SeqCst);
        // Wakes the thread that waits for connections.
        let _ = TcpStream::connect(self.address);
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

fn read(reader: &mut BufReader<TcpStream>) -> Option<Asked> {
    let mut line = || {
        let mut text = String::new();
        reader.read_line(&mut text).ok().filter(|&n| n > 0)?;
        Some(text.trim_end().to_string())
    };
    let first = line()?;
    let mut words = first.split(' ').map(String::from);
    let mut asked = Asked { method: words.next()?, path: words.next()?, ..Default::default() };
    loop {
        let line = line()?;
        let Some((name, value)) = line.split_once(':') else { break };
        asked.headers.push((name.to_lowercase(), value.trim().into()));
    }
    asked.body = vec![0; asked.header("content-length").and_then(|n| n.parse().ok()).unwrap_or(0)];
    reader.read_exact(&mut asked.body).ok()?;
    Some(asked)
}

/// Status line and headers, with the empty line after them.
pub fn head(out: &mut TcpStream, status: u16, headers: &str) -> bool {
    out.write_all(format!("HTTP/1.1 {status} Some words\r\n{headers}\r\n").as_bytes()).is_ok()
}

/// A complete answer.
pub fn answer(out: &mut TcpStream, status: u16, headers: &str, body: &[u8]) -> bool {
    head(out, status, &format!("Content-Length: {}\r\n{headers}", body.len())) && out.write_all(body).is_ok()
}
