//! A Pokemon Emerald that plays by itself, for a widget. The game is a changed one: an autopilot inside presses the
//! buttons and writes what it is doing into the game's memory.
//!
//! The emulator is a library that a helper process loads, so that neither its memory nor a crash of it is ours. The helper
//! sends pictures and a [`Status`]. [`Player`] is our side of it, and `helper` the other.

mod engine;
pub mod helper;
mod player;
mod saves;
mod status;

pub use player::{Frame, Player};
pub use status::{Doing, Status};

use std::path::Path;

/// The first argument of the helper process. Its program has to call [`helper::run`] then.
pub const HELPER: &str = "--emerald";

/// The size of a picture.
pub const WIDTH: u32 = 240;
pub const HEIGHT: u32 = 160;

const LIBRARY: &str = "emerald.dll";
const GAME: &str = "emerald.gba";
/// The game to begin with, if nothing was played yet.
const FIRST_SAVE: &str = "emerald.sav";

/// Whether the emulator and the game are in this folder. Neither comes with the program.
pub fn is_in(files: &Path) -> bool {
    files.join(LIBRARY).is_file() && files.join(GAME).is_file()
}

// To the helper: how many Ultra Balls were earned so far, two bytes each time that changes.
// From the helper: one of these bytes, and what belongs to it.
/// A status, zeros without one, and a picture.
const FRAME: u8 = 1;
/// Why it ends: a length and that much text.
const FAILED: u8 = 2;

const PICTURE: usize = (WIDTH * HEIGHT * 4) as usize;
