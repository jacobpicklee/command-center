//! Pictures of the page in `target/shots/widgets-*.png`: `cargo run -p cc-widgets --example shots`

use cc_core::{Id, Page, Result, shot};
use cc_widgets::view::{Row, SWITCH, View, paint};
use std::path::Path;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let game = Row { id: "game", name: "Corporate Clash", about: "play and update", on: true };
    let music = Row { id: "music", name: "Spotify", about: "what is playing", on: false };
    picture("page", Some(SWITCH + 1), View { rows: vec![game, music] })?;
    picture("page-empty", None, View::default())
}

fn picture(name: &str, hover: Option<Id>, view: View) -> Result<()> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
    std::fs::create_dir_all(&dir)?;
    let (w, h) = Page::OVERLAY;
    shot::png(&dir.join(format!("widgets-{name}.png")), w, h, hover, shot::DESKTOP, |c| {
        c.panel();
        c.clipped(Page::AREA, |c| paint(&view, c));
    })
}
