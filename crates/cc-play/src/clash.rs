//! Corporate Clash, https://corporateclash.net

use crate::{Error, Game, GameFile, Launch, Result, Status, Token};
use cc_net::Client;
use std::path::PathBuf;

pub struct Clash;

impl Game for Clash {
    fn id(&self) -> &'static str {
        "clash"
    }
    fn name(&self) -> &'static str {
        "Corporate Clash"
    }
    fn icon(&self) -> &'static [u8] {
        include_bytes!("clash.png")
    }
    fn characters(&self) -> (&'static str, u8) {
        ("toon", 6)
    }
    fn folder(&self) -> Option<PathBuf> {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Corporate Clash"))
    }

    fn status(&self, _net: &Client) -> Result<Status> {
        Err(Error::Failed("not written yet".into()))
    }
    fn sign_in(&self, _net: &Client, _user: &str, _password: &str) -> Result<Token> {
        Err(Error::Failed("not written yet".into()))
    }
    fn sign_out(&self, _net: &Client, _token: &Token) -> Result<()> {
        Err(Error::Failed("not written yet".into()))
    }
    fn files(&self, _net: &Client, _token: &Token) -> Result<Vec<GameFile>> {
        Err(Error::Failed("not written yet".into()))
    }
    fn launch(&self, _net: &Client, _token: &Token, _name: &str, _slot: Option<u8>) -> Result<Launch> {
        Err(Error::Failed("not written yet".into()))
    }
}
