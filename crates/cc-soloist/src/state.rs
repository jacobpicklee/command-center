//! What Soloist is doing, as plain data.

use cc_base::Image;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Everything there is to show. Comes as a whole after every change.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub link: Link,
    /// As it was last heard. Empty until the link is on, and after signing out.
    pub playback: Playback,
    /// Of `playback.track`: square, [`COVER`](crate::COVER) px at most.
    pub cover: Option<Arc<Image>>,
    /// Going to a track in the queue, skip by skip.
    pub jumping: bool,
    /// Why the last command did not work. Gone once one does.
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Link {
    /// Looking for a running Soloist, or starting one.
    #[default]
    Starting,
    On,
    /// `soloist.exe` is not where the settings say.
    Missing,
    /// A sentence to show. It tries again by itself.
    Failed(String),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Playback {
    /// Someone picked this PC in Spotify.
    pub logged_in: bool,
    /// Spotify plays here and not on another device.
    pub is_active: bool,
    pub device_name: String,
    pub status: Status,
    pub track: Track,
    /// What comes after `track`.
    pub queue: Vec<Track>,
    pub position: Position,
    /// 0 to 100.
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: Repeat,
    /// Names from the protocol. Ask with [`Playback::can`].
    pub available_actions: HashSet<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Playing,
    Paused,
    Buffering,
}

/// An empty `uri` means there is none.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Track {
    pub uri: String,
    /// Tells two entries for the same song apart. Only set in the queue.
    pub queue_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover_url: Option<String>,
    pub duration_ms: u64,
}

/// Where the track was at a moment, and how fast it moves since.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Position {
    pub position_ms: u64,
    /// Unix time.
    pub timestamp_ms: u64,
    pub speed: f64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Repeat {
    #[default]
    Off,
    /// The album or playlist.
    All,
    Track,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Can {
    Play,
    Pause,
    Next,
    Previous,
    Seek,
    Shuffle,
    Repeat,
}

impl Playback {
    /// Whether Spotify allows it right now. Ads, for example, cannot be skipped.
    pub fn can(&self, what: Can) -> bool {
        let name = match what {
            Can::Play => "play",
            Can::Pause => "pause",
            Can::Next => "skip_next",
            Can::Previous => "skip_prev",
            Can::Seek => "seek",
            Can::Shuffle => "shuffle",
            Can::Repeat => "set_repeat",
        };
        self.logged_in && self.available_actions.contains(name)
    }

    /// Where the track is at Unix time `now_ms`. Does not move unless it is playing.
    pub fn position_at(&self, now_ms: u64) -> u64 {
        let Position { position_ms, timestamp_ms, speed } = self.position;
        let moving = self.status == Status::Playing && timestamp_ms > 0;
        let elapsed = if moving { now_ms.saturating_sub(timestamp_ms) as f64 * speed.max(0.0) } else { 0.0 };
        position_ms.saturating_add(elapsed as u64).min(self.track.duration_ms)
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |t| t.as_millis() as u64)
}
