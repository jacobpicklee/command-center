//! Accounts in Windows Credential Manager, as `command-center:<game>:<name>`.

use crate::{Error, Game, Result};

/// Signs in and keeps the token under `name`, replacing an account with the same name.
pub fn add_account(_game: &dyn Game, _name: &str, _user: &str, _password: &str) -> Result<()> {
    Err(Error::Failed("not written yet".into()))
}

/// Forgets the token, here and on the server. Works without a connection; only the server does not hear of it then.
pub fn remove_account(_game: &dyn Game, _name: &str) -> Result<()> {
    Err(Error::Failed("not written yet".into()))
}

pub fn rename_account(_game: &dyn Game, _from: &str, _to: &str) -> Result<()> {
    Err(Error::Failed("not written yet".into()))
}
