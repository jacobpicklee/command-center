//! Spotify Soloist: a background program from Spotify that plays the sound. This starts it, or joins one that already
//! runs, and controls it over a web socket on this PC.

mod state;

use cc_base::{Callback, data_dir};
use std::path::PathBuf;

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
    /// Plays here instead of on another device.
    Activate,
}

/// Dropping it ends the Soloist it started. One that was already running goes on.
pub struct Soloist {}

impl Soloist {
    /// Returns at once. The state comes to `on_change`, starting with [`Link::Starting`].
    pub fn start(_settings: Settings, _on_change: Callback<State>) -> std::io::Result<Soloist> {
        Ok(Soloist {})
    }

    pub fn send(&self, _command: Command) {}

    /// Windows plays through another device now. Soloist keeps the one it opened, so the one we started is started
    /// again, and goes on where it was.
    pub fn output_changed(&self) {}

    /// Tries to connect now instead of at the next retry.
    pub fn retry(&self) {}
}

/// Gives Soloist the user's API key. Blocks for up to six seconds. The key goes to Soloist's stdin and nowhere else.
pub fn set_up_key(_settings: &Settings, _key: &str) -> Result<(), String> {
    Err("not written yet".into())
}
