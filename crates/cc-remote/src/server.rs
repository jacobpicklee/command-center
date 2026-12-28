//! Listens on this PC only, and hands each request to one function.

use crate::http::{self, Request, Response};
use cc_base::{keep_mta, log, no_panic};
use std::io;
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub type Answer = Arc<dyn Fn(Request) -> Response + Send + Sync>;

/// Requests at the same time. A phone sends two or three.
const MOST: usize = 8;
/// For a request to arrive, and for its answer to be taken.
const PATIENCE: Duration = Duration::from_secs(5);

/// Dropping it stops listening. A request that is being answered may take a moment longer.
pub struct Server {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Server {
    /// With 0, Windows picks a port.
    pub fn start(port: u16, answer: Answer) -> io::Result<Server> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread = thread::Builder::new()
            .name("cc-remote".into())
            .stack_size(128 * 1024)
            .spawn(move || no_panic((), || listen(&listener, &stopped, &answer)))?;
        Ok(Server { port, stop, thread: Some(thread) })
    }

    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        // Waiting for a connection ends only with one.
        let woken = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, self.port).into(), Duration::from_secs(1));
        match (woken, self.thread.take()) {
            (Ok(_), Some(thread)) => {
                let _ = thread.join();
            }
            (Err(e), Some(thread)) if !thread.is_finished() => log!("the server goes on: {e}"),
            _ => {}
        }
    }
}

fn listen(listener: &TcpListener, stop: &AtomicBool, answer: &Answer) {
    let busy = Arc::new(());
    let mut failed = 0;
    while failed < 20 {
        let connection = listener.accept();
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok((stream, _)) = connection else {
            failed += 1;
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        failed = 0;
        // This thread has one of them.
        if Arc::strong_count(&busy) > MOST {
            continue;
        }
        let (answer, one) = (answer.clone(), busy.clone());
        let spawned = thread::Builder::new().name("cc-remote-answer".into()).stack_size(512 * 1024).spawn(move || {
            let _one = one;
            keep_mta();
            no_panic((), || {
                let _ = serve(stream, &answer);
            });
        });
        if let Err(e) = spawned {
            log!("no thread for an answer: {e}");
        }
    }
    log!("no connection can be accepted any more");
}

fn serve(mut stream: TcpStream, answer: &Answer) -> io::Result<()> {
    stream.set_read_timeout(Some(PATIENCE))?;
    stream.set_write_timeout(Some(PATIENCE))?;
    let response = match http::read(&mut stream, Instant::now() + PATIENCE) {
        Some(request) => answer(request),
        None => Response::error(400, "This is not a request."),
    };
    response.write(&mut stream)?;
    stream.shutdown(Shutdown::Write)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    fn ask(port: u16, text: &str) -> io::Result<String> {
        let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
        stream.set_read_timeout(Some(PATIENCE))?;
        stream.write_all(text.as_bytes())?;
        let mut all = String::new();
        stream.read_to_string(&mut all)?;
        Ok(all)
    }

    #[test]
    fn answers_until_it_is_dropped() {
        let echo: Answer = Arc::new(|r| match r.path.as_str() {
            "/panic" => panic!("expected in test"),
            path => Response::ok("text/plain", path),
        });
        let server = Server::start(0, echo).unwrap();
        let port = server.port();
        let answer = ask(port, "GET /hello HTTP/1.1\r\n\r\n").unwrap();
        assert!(answer.starts_with("HTTP/1.1 200 ") && answer.ends_with("\r\n\r\n/hello"), "{answer}");
        assert!(ask(port, "nonsense\r\n\r\n").unwrap().starts_with("HTTP/1.1 400 "));
        assert_eq!(ask(port, "GET /panic HTTP/1.1\r\n\r\n").unwrap_or_default(), "");
        assert!(ask(port, "GET /again HTTP/1.1\r\n\r\n").unwrap().ends_with("/again"));
        drop(server);
        assert!(TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(3)).is_err());
        // The port is free again.
        drop(Server::start(port, Arc::new(|_| Response::ok("text/plain", ""))).unwrap());
    }

    #[test]
    fn a_port_that_is_taken_is_an_error() {
        let nothing: Answer = Arc::new(|_| Response::ok("text/plain", ""));
        let first = Server::start(0, nothing.clone()).unwrap();
        assert!(Server::start(first.port(), nothing).is_err());
    }
}
