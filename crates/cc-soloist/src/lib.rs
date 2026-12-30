//! Spotify Soloist: a background program from Spotify that plays the sound. This starts it, or joins one that already
//! runs, and controls it over a web socket on this PC.
//!
//! Threads, all of which block until something happens:
//! - `service`: takes commands, reports and deadlines, sends to Soloist, and is the only one that calls `on_change`
//! - `session`: finds or starts Soloist, connects, then reads the socket
//! - two small ones for a Soloist we started: its exit, and its stderr
//! - one for each cover, while it loads

/// Tests must not write to the log of the installed program.
#[cfg(test)]
macro_rules! log_to_stderr {
    ($($arg:tt)*) => { eprintln!($($arg)*) };
}
#[cfg(not(test))]
use cc_base::log;
#[cfg(test)]
use log_to_stderr as log;

mod cover;
mod process;
mod protocol;
mod queue_jump;
mod service;
mod session;
mod socket;
mod start;
mod state;
#[cfg(test)]
mod tests;

use cc_base::{Callback, data_dir};
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use service::{Message, Parts};

pub use state::{Can, Link, Playback, Position, Repeat, State, Status, Track, now_ms};

/// The side of [`State::cover`] in pixels, at most.
pub const COVER: u32 = 192;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Full path of `soloist.exe`, or only its name to look for it on PATH.
    pub executable: String,
    /// Where Soloist keeps its login and says how to reach it. One Soloist per folder.
    pub data_dir: PathBuf,
    /// Holds the volume to start with next time.
    pub volume_file: PathBuf,
    /// What Spotify calls this PC in its list of devices.
    pub device: String,
}

impl Settings {
    /// Soloist's own data folder, so a login made by hand works here too.
    pub fn new(executable: &str) -> Settings {
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
        Settings {
            executable: executable.trim().into(),
            data_dir: local.join(r"soloist\data"),
            volume_file: data_dir().join("soloist-volume.txt"),
            device: "command-center".into(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Command {
    Play,
    Pause,
    Next,
    Previous,
    /// To this entry of the queue. Refused if the entry at `index` no longer has this `queue_id`.
    SkipTo {
        index: usize,
        id: String,
    },
    /// Milliseconds from the start.
    Seek(u64),
    /// 0 to 100.
    Volume(u8),
    Shuffle(bool),
    Repeat(Repeat),
    /// An album, a playlist or a song, from its beginning.
    Start(String),
    /// A song, before what comes next by itself.
    Enqueue(String),
    /// Plays here instead of on another device.
    Activate,
}

/// Dropping it ends the Soloist it started. One that was already running goes on.
pub struct Soloist {
    tx: Sender<Message>,
    thread: Option<JoinHandle<()>>,
}

impl Soloist {
    /// Returns at once. The state comes to `on_change`, starting with [`Link::Starting`].
    pub fn start(settings: Settings, on_change: Callback<State>) -> std::io::Result<Soloist> {
        Soloist::with(settings, Parts::default(), on_change)
    }

    fn with(settings: Settings, parts: Parts, on_change: Callback<State>) -> std::io::Result<Soloist> {
        let (tx, rx) = mpsc::channel();
        let sender = tx.clone();
        let thread = thread::Builder::new()
            .name("soloist".into())
            .spawn(move || cc_base::no_panic((), || service::run(settings, parts, on_change, sender, rx)))?;
        Ok(Soloist { tx, thread: Some(thread) })
    }

    /// Not kept for later: without a connection it only sets [`State::error`].
    pub fn send(&self, command: Command) {
        let _ = self.tx.send(Message::Command(command));
    }

    /// Windows plays through another device now. Soloist keeps the one it opened, so the one we started is started
    /// again, and goes on where it was.
    pub fn output_changed(&self) {
        let _ = self.tx.send(Message::OutputChanged);
    }

    /// Tries to connect now instead of at the next retry. After [`Link::Missing`] this is the only way to look again.
    pub fn retry(&self) {
        let _ = self.tx.send(Message::Retry);
    }
}

impl Drop for Soloist {
    fn drop(&mut self) {
        let _ = self.tx.send(Message::Stop);
        if let Some(thread) = self.thread.take() {
            process::join(thread, 3_000);
        }
    }
}

/// Gives Soloist the user's API key. Blocks for up to six seconds. The key goes to Soloist's stdin and nowhere else.
pub fn set_up_key(settings: &Settings, key: &str) -> Result<(), String> {
    start::set_up_key(settings, &|settings| start::key_arguments(settings), key)
}
