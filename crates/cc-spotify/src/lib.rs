//! The user's own Spotify library, through Spotify's Web API: playlists, liked songs, and starting a song in the
//! middle of them on a device of theirs. It makes no sound itself; that is what `cc-soloist` is for.
//!
//! Every call blocks. Make them on a worker, and only because the user opened or clicked something.

mod account;
mod auth;
mod parse;
mod random;
mod sign_in;
mod store;
#[cfg(test)]
mod tests;

use std::fmt;

pub use account::Account;
pub use sign_in::{REDIRECT, SignIn, Stop};

/// Songs in one answer.
pub const PAGE: usize = 50;

pub type Result<T> = std::result::Result<T, Error>;

/// `Display` gives a sentence to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Spotify no longer takes the sign-in. It is removed already.
    SignedOut,
    /// Too many questions in a short time.
    TooMany,
    Net(cc_net::Error),
    /// Spotify's status, and what it says about it.
    Refused(u16, String),
    /// The answer is not what Spotify's documentation says.
    Garbled,
    /// Spotify does not list the device that should play.
    NoDevice,
    /// The user gave up signing in.
    Cancelled,
    /// Windows could not do its part.
    Windows(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::SignedOut => write!(f, "The sign-in to Spotify has ended. Sign in again on the Music page."),
            Error::TooMany => write!(f, "Spotify wants a break. Try again in a minute."),
            Error::Net(why) => write!(f, "{why}"),
            Error::Refused(status, why) if why.is_empty() => write!(f, "Spotify refused with error {status}"),
            Error::Refused(_, why) => write!(f, "Spotify refused: {why}"),
            Error::Garbled => write!(f, "Spotify gave an answer that makes no sense here"),
            Error::NoDevice => write!(f, "Spotify does not list this PC as a device yet. Try again in a moment."),
            Error::Cancelled => write!(f, "Not signed in"),
            Error::Windows(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<cc_net::Error> for Error {
    fn from(error: cc_net::Error) -> Error {
        Error::Net(error)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Playlist {
    /// Only letters and digits.
    pub id: String,
    pub name: String,
    pub owner: String,
    pub songs: usize,
}

impl Playlist {
    pub fn uri(&self) -> String {
        format!("spotify:playlist:{}", self.id)
    }
}

/// Where songs are listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    Liked,
    /// Its [`Playlist::id`].
    Playlist(String),
}

/// One entry of a list. Those that Spotify cannot play are in it too, so that every other one keeps its place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Song {
    /// Empty if it cannot be played.
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub duration_ms: u64,
}

/// Part of a list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Songs {
    pub songs: Vec<Song>,
    /// In the whole list.
    pub total: usize,
}
