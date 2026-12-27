//! Accounts, files and starting, the same for every game. A game only describes itself, see [`Game`]. The exception is
//! [`wow`], where Battle.net does all of that.
//!
//! Everything here that takes time blocks: call it from `ctx.worker`.

mod account;
pub mod addons;
mod clash;
mod files;
mod memory;
mod net;
mod paths;
pub mod playing;
mod process;
mod progress;
mod run;
mod sha1;
mod staging;
#[cfg(test)]
mod testing;
mod unpack;
mod update;
pub mod wow;

use cc_net::Client;
use std::fmt;
use std::path::PathBuf;
use windows::Win32::Foundation::WIN32_ERROR;

pub use account::{add_account, remove_account, rename_account};
pub use files::{Check, Progress, check, forget_checked, update};
pub use run::{Running, is_running, start, status};

/// Every game there is, in the order the overlay lists them.
pub static GAMES: &[&dyn Game] = &[&clash::Clash];

pub type Result<T> = std::result::Result<T, Error>;

/// `Display` gives a sentence to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The user stopped it.
    Stopped,
    /// The server no longer takes this account's token, or there is none: sign in again.
    SignedOut,
    Failed(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Stopped => write!(f, "Stopped"),
            Error::SignedOut => write!(f, "Sign in again"),
            Error::Failed(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<cc_net::Error> for Error {
    fn from(e: cc_net::Error) -> Error {
        match e {
            cc_net::Error::Stopped => Error::Stopped,
            e => Error::Failed(e.to_string()),
        }
    }
}

/// What signs an account in instead of its password. Only Credential Manager keeps it.
#[derive(Clone, PartialEq, Eq)]
pub struct Token(String);

impl Token {
    /// `None` if it could not be one. It goes into a header, so a line break in it would be dangerous.
    fn new(text: String) -> Option<Token> {
        let fits = (1..=2000).contains(&text.len()) && text.bytes().all(|b| b.is_ascii_graphic());
        fits.then_some(Token(text))
    }
}

impl fmt::Debug for Token {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "Token(..)")
    }
}

/// What is different from one game to the next. The shared code does the rest.
pub trait Game: Sync {
    /// Names it in the config, in Credential Manager and in the overlay. Never change it.
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    /// A PNG, 64 px square.
    fn icon(&self) -> &'static [u8];
    /// What the game calls an account's characters, and how many of them it has at most.
    fn characters(&self) -> (&'static str, u8);
    /// Where it is installed, or will be.
    fn folder(&self) -> Option<PathBuf>;

    fn status(&self, net: &Client) -> Result<Status>;
    /// Exchanges a login for a token. The password is not kept.
    fn sign_in(&self, net: &Client, user: &str, password: &str) -> Result<Token>;
    /// Makes the server forget a token.
    fn sign_out(&self, net: &Client, token: &Token) -> Result<()>;
    /// Every file that belongs to the game.
    fn files(&self, net: &Client, token: &Token) -> Result<Vec<GameFile>>;
    /// Signs in to play as `name`, with the character `slot` counted from 0.
    fn launch(&self, net: &Client, token: &Token, name: &str, slot: Option<u8>) -> Result<Launch>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    /// As the game writes it, such as `v1.12.3`.
    pub version: String,
    pub players: Option<u32>,
    /// Why nobody can play right now.
    pub closed: Option<String>,
    /// Something the user should know, such as that updating may no longer work.
    pub notice: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameFile {
    /// Relative to the game's folder, with forward slashes. Comes from a server: check it before using it.
    pub path: String,
    /// Of the installed file.
    pub sha1: [u8; 20],
    /// Where the gzipped file is.
    pub url: String,
}

/// How to start it. Not `Debug`: the environment holds what signs the player in.
pub struct Launch {
    pub exe: PathBuf,
    pub folder: PathBuf,
    /// Added to ours.
    pub environment: Vec<(&'static str, String)>,
}

fn failed<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::Failed(why.into()))
}

/// One line for the log. Never with a token, a password, an account's name or what a server said about one.
fn note(text: &str) {
    #[cfg(not(test))]
    cc_base::log!("{text}");
    // The log belongs to the user. Tests look at what would be in it instead.
    #[cfg(test)]
    testing::NOTES.lock().unwrap_or_else(|e| e.into_inner()).push(text.into());
}

/// Windows' own words, without the code that `io::Error` adds.
fn reason(e: &std::io::Error) -> String {
    let Some(code) = e.raw_os_error() else { return e.to_string() };
    let text = windows::core::Error::from(WIN32_ERROR(code as u32)).message();
    if text.is_empty() { e.to_string() } else { text.trim_end_matches('.').to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_token_never_shows() {
        let token = Token::new("invented-secret".into()).unwrap();
        assert_eq!(format!("{token:?} {:?}", Some(&token)), "Token(..) Some(Token(..))");
    }

    #[test]
    fn only_what_fits_into_a_header_is_a_token() {
        for wrong in ["", "a b", "a\r\nHost: elsewhere", "a\0", "ünï"] {
            assert!(Token::new(wrong.into()).is_none(), "{wrong:?}");
        }
        assert!(Token::new("x".repeat(2001)).is_none());
        assert!(Token::new("abc.DEF-123_=".into()).is_some());
    }

    #[test]
    fn reasons_have_no_codes() {
        let text = reason(&std::io::Error::from_raw_os_error(5));
        assert!(!text.is_empty() && !text.contains('5') && !text.contains("os error"), "{text}");
    }
}
