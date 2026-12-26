//! Pictures of every state in `target/shots/switcher-*.png`: `cargo run -p cc-switcher --example shots`
//!
//! Windows and their contents are invented. The real previews come from Windows and are in no picture.

use cc_core::theme::Color;
use cc_core::{Bitmap, Canvas, Id, Image, Rect, Result, TextField, shot};
use cc_switcher::layout::{Layout, Room, fit, preview, preview_height};
use cc_switcher::view::{CLOSE, TILE, Tile, View, paint};
use std::path::Path;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const DESK: (f32, f32) = (1707.0, 960.0);

#[derive(Clone, Copy)]
struct Win {
    title: &'static str,
    /// Width and height. `None` has no preview.
    size: Option<(f32, f32)>,
    colors: [u32; 3],
}

const WEB: Win = win("Modules - Rust by Example", 1600.0, 900.0, [0xffffff, 0xd5dbe3, 0x4a90d9]);
const CODE: Win = win("command-center", 1600.0, 900.0, [0x141416, 0x1c1c20, 0xd6458b]);
const CHAT: Win = win("#general", 1280.0, 800.0, [0x313338, 0x2b2d31, 0x5865f2]);
const FILES: Win = win("Downloads", 1200.0, 800.0, [0x191919, 0x202020, 0xffcf4b]);
const TERM: Win = win("cargo test", 1190.0, 700.0, [0x0c0c0c, 0x2b2b2b, 0x16c60c]);
const SMALL: Win = Win { title: "Weather for the weekend", size: None, colors: [0, 0, 0x4a90d9] };
const SHOP: Win = win("Library", 1600.0, 900.0, [0x1b2838, 0x171d25, 0xb0563b]);
const NOTE: Win = win("shopping list.txt", 630.0, 700.0, [0x272727, 0x1f1f1f, 0x4cc2ff]);
const WEEKS: Win = win("Two weeks of notes.txt", 910.0, 700.0, [0x272727, 0x1f1f1f, 0x4cc2ff]);
const TINY: Win = win("Volume", 220.0, 90.0, [0x303040, 0x404050, 0xf9e2af]);
const TALL: Win = win("A very long title that nobody can read to its end here", 420.0, 1300.0, FILES.colors);
const FLAT: Win = win("A timeline over three monitors", 5560.0, 900.0, SHOP.colors);

const fn win(title: &'static str, w: f32, h: f32, colors: [u32; 3]) -> Win {
    Win { title, size: Some((w, h)), colors }
}

/// A disc.
fn icon(color: u32, px: u32) -> Option<Bitmap> {
    let [b, g, r, _] = color.to_le_bytes();
    let middle = px as f32 / 2.0;
    let pixel = |i: u32| {
        let (x, y) = ((i % px) as f32 + 0.5 - middle, (i / px) as f32 + 0.5 - middle);
        let a = (middle - x.hypot(y)).clamp(0.0, 1.0);
        [b, g, r, 255].map(|c| (c as f32 * a) as u8)
    };
    Bitmap::new(&Image { w: px, h: px, bgra: (0..px * px).flat_map(pixel).collect() }).ok()
}

/// A pretend window, where Windows would draw the real one.
fn content(c: &Canvas, r: Rect, [back, bar, mark]: [u32; 3]) {
    let part = |x: f32, y: f32, w: f32, h: f32, color| {
        c.fill(Rect::new(r.x + x * r.w, r.y + y * r.h, w * r.w, h * r.h), 0.0, Color::hex(color));
    };
    part(0.0, 0.0, 1.0, 1.0, back);
    part(0.0, 0.0, 1.0, 0.1, bar);
    part(0.0, 0.1, 0.2, 0.9, bar);
    part(0.26, 0.2, 0.3, 0.06, mark);
    for (i, w) in [0.62, 0.5, 0.66, 0.35, 0.58, 0.44].into_iter().enumerate() {
        part(0.26, 0.36 + i as f32 * 0.09, w, 0.025, 0x9a9aa6);
    }
}

struct Shot {
    wins: Vec<Win>,
    /// All windows, if only some are shown.
    of: Vec<Win>,
    selected: usize,
    pointed: Option<usize>,
    typed: &'static str,
    screen: (f32, f32),
}

fn shot(wins: &[Win], selected: usize) -> Shot {
    Shot { wins: wins.to_vec(), of: wins.to_vec(), selected, pointed: None, typed: "", screen: DESK }
}

fn save(name: &str, s: &Shot, hover: Option<Id>) -> Result<()> {
    let aspects = |wins: &[Win]| wins.iter().map(|w| w.size.map_or(1.5, |(w, h)| w / h)).collect::<Vec<f32>>();
    let room = Room::on(s.screen);
    let height = preview_height(&aspects(&s.of), room);
    let layout = Layout::new(&aspects(&s.wins), height, !s.typed.is_empty(), room, s.selected, 0);
    let mut field = TextField::default();
    field.set(s.typed);
    let tile = |w: &Win| Tile {
        icon: icon(w.colors[2], 18),
        title: w.title.into(),
        hits: w.title.to_lowercase().find(s.typed).map_or(vec![], |at| (at..at + s.typed.len()).collect()),
        instead: w.size.is_none().then(|| icon(w.colors[2], 48)),
    };
    let view = View {
        field: (!s.typed.is_empty()).then_some(field),
        tiles: s.wins.iter().map(tile).collect(),
        selected: s.selected,
        pointed: s.pointed,
        layout: layout.clone(),
    };
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots").join(format!("switcher-{name}.png"));
    println!("{name}: {:.0} x {:.0}, previews {height} high", layout.size.0, layout.size.1);
    shot::png(&path, layout.size.0, layout.size.1, hover, shot::DESKTOP, |c| {
        paint(&view, c);
        for (i, w) in s.wins.iter().enumerate() {
            if let (Some(tile), Some(size)) = (layout.visible(i), w.size) {
                content(c, fit(size, preview(tile)), w.colors);
            }
        }
    })
}

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let _ = std::fs::create_dir_all(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots"));
    let eight = [WEB, CODE, CHAT, FILES, TERM, SMALL, SHOP, NOTE];
    let fourteen = [WEB, CODE, CHAT, FILES, TERM, SMALL, SHOP, NOTE, FILES, TERM, WEB, CHAT, NOTE, CODE];

    save("open", &shot(&eight, 1), None)?;
    save("few", &shot(&[CODE, WEB, CHAT], 1), None)?;
    save("one", &shot(&[NOTE], 0), None)?;
    save("none", &shot(&[], 0), None)?;
    save("many", &Shot { pointed: Some(3), ..shot(&fourteen, 3) }, Some(TILE + 3))?;
    save("close", &Shot { pointed: Some(5), ..shot(&eight, 2) }, Some(CLOSE + 5))?;
    save("typing", &Shot { of: eight.into(), typed: "wee", ..shot(&[SMALL, WEEKS], 0) }, None)?;
    save("nothing-found", &Shot { of: eight.into(), typed: "something else", ..shot(&[], 0) }, None)?;
    save("shapes", &shot(&[TALL, FLAT, TINY, SMALL, WEB], 0), None)?;
    let crowd: Vec<Win> = fourteen.into_iter().cycle().take(80).collect();
    save("crowd", &Shot { screen: (1280.0, 720.0), ..shot(&crowd, 70) }, None)?;
    save("upright", &Shot { screen: (1080.0, 1920.0), ..shot(&fourteen, 1) }, None)
}
