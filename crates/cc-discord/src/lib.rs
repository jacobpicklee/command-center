//! Talks to the Discord that runs on this PC, through the local interface it offers to other programs. Nothing is
//! injected or changed. Every call blocks: use it on a thread of its own.

mod auth;
mod frame;
mod friends;
pub mod helper;
mod model;
mod pipe;
mod sdk;
mod session;
mod signal;
mod store;

pub use auth::{Proof, Token, exchange};
pub use friends::{Chat, Friend, Friends, HELPER, Said, Status};
pub use model::{Channels, Note, Place, State};
pub use pipe::is_discord;
pub use session::{Link, Session};

use serde_json::{Value, json};
use std::fmt;
use std::time::{Duration, Instant};

use frame::{CLOSE, FRAME, HANDSHAKE, PING, PONG};
use pipe::Pipe;
use signal::Signals;

pub type Result<T> = std::result::Result<T, Error>;

/// `Display` gives a sentence to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No Discord is running, or it offers no pipe.
    NotRunning,
    /// Something other than Discord answers on its pipe. Holds the program's file name.
    Stranger(String),
    /// Discord hung up, or Windows says why the pipe broke.
    Closed(String),
    /// Discord said no, with its code and reason.
    Refused(i64, String),
    TimedOut,
    /// Our side does not want the answer any more.
    Stopped,
    /// The answer is not what Discord documents.
    Garbled(&'static str),
    Net(cc_net::Error),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::NotRunning => write!(f, "Discord is not running"),
            Error::Stranger(name) => write!(f, "{name} answers in place of Discord"),
            Error::Closed(why) => write!(f, "Discord closed the connection: {why}"),
            Error::Refused(code, why) => write!(f, "Discord refused: {why} ({code})"),
            Error::TimedOut => write!(f, "Discord did not answer in time"),
            Error::Stopped => write!(f, "Stopped"),
            Error::Garbled(what) => write!(f, "Discord sent something unexpected: {what}"),
            Error::Net(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for Error {}

/// Something that happened in Discord.
#[derive(Clone, PartialEq)]
pub struct Event {
    pub name: String,
    pub data: Value,
}

pub struct Discord {
    /// Who is signed in to Discord, if it says so.
    user: Option<String>,
    pipe: Pipe,
    asked: u64,
    /// Arrived while an answer was awaited.
    events: std::collections::VecDeque<Event>,
}

impl Discord {
    /// Finds Discord and introduces the app with this id.
    pub fn connect(client_id: &str) -> Result<Discord> {
        Discord::connect_with(client_id, Signals::new().map_err(|e| Error::Closed(e.message()))?)
    }

    fn connect_with(client_id: &str, signals: Signals) -> Result<Discord> {
        let mut discord = Discord { user: None, pipe: Pipe::open(signals)?, asked: 0, events: Default::default() };
        discord.pipe.write(&frame::encode(HANDSHAKE, &json!({ "v": 1, "client_id": client_id })))?;
        let until = Some(Instant::now() + Duration::from_secs(10));
        let ready = discord.message(until, false)?;
        match ready["evt"].as_str() {
            Some("READY") => {
                discord.user = model::id(&ready["data"]["user"]["id"]);
                Ok(discord)
            }
            Some("ERROR") => Err(refused(&ready["data"])),
            _ => Err(Error::Garbled("no greeting")),
        }
    }

    /// The id of the account that Discord is signed in to.
    pub fn user(&self) -> Option<&str> {
        self.user.as_deref()
    }

    /// Sends a command and waits for its answer.
    pub fn call(&mut self, command: &str, args: Value, patience: Duration) -> Result<Value> {
        self.ask(json!({ "cmd": command, "args": args }), patience)
    }

    /// Asks to hear about an event, which then comes out of [`Discord::next`].
    pub fn subscribe(&mut self, event: &str, args: Value) -> Result<()> {
        self.ask(json!({ "cmd": "SUBSCRIBE", "evt": event, "args": args }), Duration::from_secs(10)).map(|_| ())
    }

    pub fn unsubscribe(&mut self, event: &str, args: Value) -> Result<()> {
        self.ask(json!({ "cmd": "UNSUBSCRIBE", "evt": event, "args": args }), Duration::from_secs(10)).map(|_| ())
    }

    /// The next event, or `None` when nothing happens for that long.
    pub fn next(&mut self, patience: Duration) -> Result<Option<Event>> {
        self.wait(Some(Instant::now() + patience))
    }

    /// `None` also when woken up.
    fn wait(&mut self, until: Option<Instant>) -> Result<Option<Event>> {
        if let Some(event) = self.events.pop_front() {
            return Ok(Some(event));
        }
        loop {
            match self.message(until, true) {
                Ok(message) => {
                    if let Some(event) = event(&message) {
                        return Ok(Some(event));
                    }
                }
                Err(Error::TimedOut) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
    }

    fn ask(&mut self, mut question: Value, patience: Duration) -> Result<Value> {
        /// More than Discord sends while it answers. A flood drops the oldest.
        const WAITING: usize = 256;
        self.asked += 1;
        let nonce = self.asked.to_string();
        question["nonce"] = json!(nonce);
        self.pipe.write(&frame::encode(FRAME, &question))?;
        let until = Some(Instant::now() + patience);
        loop {
            let mut message = self.message(until, false)?;
            if message["nonce"].as_str() == Some(&nonce) {
                return match message["evt"].as_str() {
                    Some("ERROR") => Err(refused(&message["data"])),
                    _ => Ok(message["data"].take()),
                };
            }
            if let Some(event) = event(&message) {
                if self.events.len() == WAITING {
                    self.events.pop_front();
                }
                self.events.push_back(event);
            }
        }
    }

    /// The next message, with pings answered on the way.
    fn message(&mut self, until: Option<Instant>, wakes: bool) -> Result<Value> {
        loop {
            let (kind, body) = self.pipe.frame(until, wakes)?;
            match kind {
                FRAME => return Ok(body),
                PING => self.pipe.write(&frame::encode(PONG, &body))?,
                CLOSE => return Err(refused(&body)),
                _ => {}
            }
        }
    }
}

fn event(message: &Value) -> Option<Event> {
    if message["cmd"].as_str() != Some("DISPATCH") {
        return None;
    }
    Some(Event { name: message["evt"].as_str()?.to_owned(), data: message["data"].clone() })
}

fn refused(data: &Value) -> Error {
    let why = data["message"].as_str().unwrap_or("no reason given");
    Error::Refused(data["code"].as_i64().unwrap_or(0), why.chars().take(200).collect())
}
