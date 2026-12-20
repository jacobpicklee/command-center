//! Starting a game and noticing when it ends.

use crate::{Error, Game, Result, Status};
use cc_base::Callback;

/// A started game. Dropping it only stops watching: the game goes on.
#[derive(Debug)]
pub struct Running {
    pid: u32,
}

impl Running {
    pub fn pid(&self) -> u32 {
        self.pid
    }
}

pub fn status(_game: &dyn Game) -> Result<Status> {
    Err(Error::Failed("not written yet".into()))
}

/// Signs `account` in and starts the game. `on_exit` is called once, with the process id, when that process ends.
pub fn start(_game: &dyn Game, _account: &str, _slot: Option<u8>, _on_exit: Callback<u32>) -> Result<Running> {
    Err(Error::Failed("not written yet".into()))
}

/// Whether any program from the game's folder runs, whoever started it.
pub fn is_running(_game: &dyn Game) -> bool {
    false
}
