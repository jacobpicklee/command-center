//! Accounts, files and starting, the same for every game. A game only describes itself, see [`Game`].
//!
//! Everything here that takes time blocks: call it from `ctx.worker`.

mod account;
mod clash;
mod files;
mod run;

use cc_net::Client;
use std::fmt;
use std::path::PathBuf;

pub use account::{add_account, remove_account, rename_account};
pub use files::{Check, Progress, check, update};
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
