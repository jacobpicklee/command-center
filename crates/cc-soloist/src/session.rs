//! The connection to one Soloist: finds or starts it, then reads what it says until told to stop. All on one thread,
//! which is also the only owner of the process.

use crate::process::{Child, Event, Piped, Tail, join, wait};
use crate::socket::{self, Incoming, Reader, Writer};
use crate::start::{self, Arguments, Changes};
use crate::{Settings, log, protocol};
use cc_base::no_panic;
use serde_json::Value;
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Windows takes two seconds to report a refused connection, even on this PC.
const CONNECT: Duration = Duration::from_millis(300);
const ANSWER: Duration = Duration::from_secs(2);
const SEND: Duration = Duration::from_millis(500);
const FIRST_RETRY: Duration = Duration::from_millis(250);
const LAST_RETRY: Duration = Duration::from_secs(5);

pub enum Report {
    /// `owned`: we started it.
    Connected {
        writer: Writer,
        owned: bool,
    },
    Heard(Value),
    Ping(Vec<u8>),
    /// The connection is gone, and why. The session tries again by itself.
    Dropped(String),
    /// The last one.
    Ended(End),
}

#[derive(Debug, PartialEq, Eq)]
pub enum End {
    /// There is no `soloist.exe`.
    Missing,
    Failed(String),
    /// The Soloist that was already running is gone. Time to look again.
    Gone,
}

/// Dropping it ends the Soloist it started.
pub struct Session {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

/// What others may do to the thread while it blocks.
struct Shared {
    stop: Event,
    /// Try to connect now.
    poke: Event,
    stream: Mutex<Option<TcpStream>>,
}

impl Shared {
    fn stream(&self) -> MutexGuard<'_, Option<TcpStream>> {
        self.stream.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends whatever the thread is doing with the socket.
    fn hang_up(&self) {
        if let Some(stream) = self.stream().as_ref() {
            socket::hang_up(stream);
        }
    }
}

impl Session {
    /// `patience`: how long to try the same address again if the Soloist there is not ours.
    pub fn start(
        settings: Settings,
        arguments: Box<Arguments>,
        patience: Duration,
        report: impl Fn(Report) + Send + 'static,
    ) -> std::io::Result<Session> {
        let shared = Arc::new(Shared { stop: Event::new()?, poke: Event::new()?, stream: Mutex::new(None) });
        let worker = Worker { settings, arguments, patience, shared: shared.clone(), report: Box::new(report) };
        let thread = thread::Builder::new().name("soloist-session".into()).spawn(move || {
            let end = no_panic(End::Failed("The connection to Soloist broke.".into()), || worker.run());
            worker.say(Report::Ended(end));
        })?;
        Ok(Session { shared, thread: Some(thread) })
    }

    /// Instead of at the next retry.
    pub fn try_now(&self) {
        self.shared.poke.set();
    }

    pub fn hang_up(&self) {
        self.shared.hang_up();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // In this order: a stream that comes after the event is not used any more.
        self.shared.stop.set();
        self.shared.hang_up();
        if let Some(thread) = self.thread.take() {
            join(thread, 2_000);
        }
    }
}

struct Worker {
    settings: Settings,
    arguments: Box<Arguments>,
    patience: Duration,
    shared: Arc<Shared>,
    report: Box<dyn Fn(Report) + Send>,
}

/// A connection, with the first thing Soloist said on it.
struct Link {
    reader: Reader,
    writer: Writer,
    greeting: Value,
}

/// A Soloist we started.
struct Owned {
    child: Child,
    exit: Option<JoinHandle<()>>,
    tail: Tail,
}

impl Drop for Owned {
    fn drop(&mut self) {
        self.child.kill();
        if let Some(thread) = self.exit.take() {
            join(thread, 500);
        }
    }
}

impl Worker {
    fn run(&self) -> End {
        let Some(exe) = start::find_executable(&self.settings.executable) else { return End::Missing };
        match self.open(&exe) {
            Ok((owned, address, link)) => self.keep(owned, address, link),
            Err(why) => End::Failed(why),
        }
    }

    fn open(&self, exe: &Path) -> Result<(Option<Owned>, SocketAddr, Link), String> {
        let folder = &self.settings.data_dir;
        start::check(&self.settings)?;
        let address = start::read_endpoint(folder)?;
        let running = match start::read_pid(folder)? {
            Some(pid) => start::runs(pid, exe)?,
            None => false,
        };
        match (running, address.and_then(|a| Some((a, self.connect(a)?)))) {
            (true, Some((address, link))) => Ok((None, address, link)),
            (true, None) => Err("Soloist is already running, but its local API is unavailable. Restart that instance \
                                 with --ws 127.0.0.1:0. Retrying automatically."
                .into()),
            (false, Some(_)) => {
                Err("A local API is running, but its Soloist process could not be verified. Check the \
                                     data directory or restart Soloist. Retrying automatically."
                    .into())
            }
            (false, None) => self.start_one(exe).map(|(owned, address, link)| (Some(owned), address, link)),
        }
    }

    fn start_one(&self, exe: &Path) -> Result<(Owned, SocketAddr, Link), String> {
        let folder = &self.settings.data_dir;
        std::fs::create_dir_all(folder).map_err(|e| format!("Could not open the Soloist data directory: {e}"))?;
        let cannot = |e: std::io::Error| format!("Could not start Soloist: {e}");
        let changes = Changes::of(folder).map_err(|e| cannot(e.into()))?;
        if self.stopped() {
            return Err(String::new()); // nobody listens any more
        }
        let (child, stderr) = Child::start(exe, &(self.arguments)(&self.settings), Piped::Stderr).map_err(cannot)?;
        let shared = self.shared.clone();
        // A program that Soloist has started may keep the socket open after Soloist's own end.
        let exit = child.on_exit(move || shared.hang_up()).map_err(cannot)?;
        let mut owned = Owned { child, exit: Some(exit), tail: Tail::of(stderr).map_err(cannot)? };
        let end = Instant::now() + start::LIMIT;
        loop {
            // The files of an earlier Soloist must not lead to somebody else.
            let ours = start::read_pid(folder).ok().flatten() == Some(owned.child.id);
            let address = start::read_endpoint(folder).ok().flatten().filter(|_| ours);
            if let Some(address) = address
                && let Some(link) = self.connect(address)
            {
                return Ok((owned, address, link));
            }
            // Windows may be late to tell about a file that stays open, so look now and then until the time is up.
            let pause = Duration::from_millis(if address.is_some() { 100 } else { 1_000 });
            let left = end.saturating_duration_since(Instant::now());
            match wait(&[self.shared.stop.handle(), owned.child.handle(), changes.handle()], Some(left.min(pause))) {
                Some(0) => return Err(String::new()),
                Some(1) => {
                    let code = owned.child.exit_code().unwrap_or_default();
                    owned.child.kill(); // what it has started may still hold its stderr
                    return Err(start::why_it_ended(code, &owned.tail.text()));
                }
                Some(_) => changes.again(),
                None => {}
            }
            if left.is_zero() {
                return Err("Soloist did not open its local API within six seconds. Check the API key and data \
                            directory. Retrying automatically."
                    .into());
            }
        }
    }

    fn connect(&self, address: SocketAddr) -> Option<Link> {
        let stream = TcpStream::connect_timeout(&address, CONNECT).ok()?;
        {
            let mut shared = self.shared.stream();
            if self.stopped() {
                return None;
            }
            *shared = Some(stream.try_clone().ok()?);
        }
        let link = self.greet(stream, address);
        if link.is_none() {
            *self.shared.stream() = None;
        }
        link
    }

    fn greet(&self, stream: TcpStream, address: SocketAddr) -> Option<Link> {
        stream.set_read_timeout(Some(ANSWER)).ok()?;
        let _ = stream.set_nodelay(true);
        let (mut reader, writer) = socket::handshake(stream, address).ok()?;
        let Ok(Incoming::Text(text)) = reader.next() else { return None };
        let greeting = serde_json::from_str(&text).ok().filter(protocol::is_greeting)?;
        reader.set_patience(None).ok()?; // from here on silence is normal
        writer.set_patience(Some(SEND)).ok()?;
        Some(Link { reader, writer, greeting })
    }

    /// Reads, and connects again when the connection breaks.
    fn keep(&self, owned: Option<Owned>, address: SocketAddr, link: Link) -> End {
        let mut link = Some(link);
        let mut pause = FIRST_RETRY;
        let mut lost = Instant::now();
        loop {
            if let Some(Link { mut reader, writer, greeting }) = link.take() {
                let since = Instant::now();
                self.say(Report::Connected { writer, owned: owned.is_some() });
                self.say(Report::Heard(greeting));
                let why = self.read(&mut reader);
                *self.shared.stream() = None;
                self.shared.poke.reset();
                self.say(Report::Dropped(why));
                lost = Instant::now();
                if since.elapsed() > LAST_RETRY {
                    pause = FIRST_RETRY;
                }
            }
            let left = self.patience.saturating_sub(lost.elapsed());
            let mut handles = vec![self.shared.stop.handle(), self.shared.poke.handle()];
            match &owned {
                Some(owned) => handles.push(owned.child.handle()),
                None if left.is_zero() => return End::Gone,
                None => pause = pause.min(left),
            }
            match wait(&handles, Some(pause)) {
                Some(0) => return End::Gone,
                Some(1) if owned.is_none() => return End::Gone,
                Some(1) => self.shared.poke.reset(),
                Some(_) => {
                    return End::Failed(
                        "Soloist exited. Retrying automatically. Check the API key and installed build if this \
                         continues."
                            .into(),
                    );
                }
                None => {}
            }
            pause = (pause * 2).min(LAST_RETRY);
            link = self.connect(address);
        }
    }

    /// Returns why it ended.
    fn read(&self, reader: &mut Reader) -> String {
        loop {
            match reader.next() {
                Ok(Incoming::Text(text)) => match serde_json::from_str(&text) {
                    Ok(event) => self.say(Report::Heard(event)),
                    Err(_) => return "Soloist sent an invalid response. Reconnecting…".into(),
                },
                Ok(Incoming::Ping(payload)) => self.say(Report::Ping(payload)),
                Ok(Incoming::Closed) => return "Soloist disconnected. Reconnecting…".into(),
                Err(e) => {
                    if !self.stopped() {
                        log!("connection lost: {e}");
                    }
                    return "The Soloist connection was lost. Reconnecting…".into();
                }
            }
        }
    }

    fn say(&self, report: Report) {
        (self.report)(report);
    }

    fn stopped(&self) -> bool {
        self.shared.stop.is_set()
    }
}
