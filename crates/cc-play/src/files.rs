//! Comparing the installed files with the ones the server lists, and fetching those that differ.

use crate::{Error, Game, GameFile, Result};
use cc_base::Callback;
use std::sync::atomic::AtomicBool;

/// What [`check`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Check {
    /// How many files the game has.
    pub files: usize,
    /// Missing or different. Nothing to do if empty.
    pub outdated: Vec<GameFile>,
    /// How much there is to download.
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Checking {
        done: usize,
        of: usize,
    },
    Downloading {
        /// Files that are finished.
        done: usize,
        of: usize,
        bytes: u64,
        of_bytes: u64,
    },
    /// Everything is here and checked, and moves into the game's folder. Stopping has no effect any more.
    Installing,
}

/// Compares every file with what the server lists for `account`. Progress comes at most five times a second.
pub fn check(_game: &dyn Game, _account: &str, _stop: &AtomicBool, _progress: &Callback<Progress>) -> Result<Check> {
    Err(Error::Failed("not written yet".into()))
}

/// Downloads what `check` found. The game's folder changes only once every file is here and checked. Refuses while the
/// game is running. What was already downloaded is kept for the next time.
pub fn update(_game: &dyn Game, _check: &Check, _stop: &AtomicBool, _progress: &Callback<Progress>) -> Result<()> {
    Err(Error::Failed("not written yet".into()))
}
