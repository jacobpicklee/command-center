//! Pictures of every state, with invented data: `cargo run -p cc-clipboard --example shots`

use cc_clipboard::VISIBLE;
use cc_clipboard::view::{self, PICTURE_H, PICTURE_W, ROWS, Row, View, WIDTH, What};
use cc_core::{Bitmap, Image, Result, TextField, shot};
use std::path::Path;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

const TEXTS: [&str; 5] = [
    "Buy milk, eggs and a new battery for the bathroom scale",
    "fn main() {\n    let answer = 6 * 7;\n    println!(\"{answer}\");\n}",
    "https://example.com/a/long/address/that/does/not/end?with=many&parts=that&nobody=reads&and=more&of=them&after=that",
    "ok",
    "The quick brown fox jumps over the lazy dog, and then does it again, because one sentence would fit on a single \
     line and this one is here to show what happens with a text that needs a third.",
];

fn text(text: &str, seconds: i64) -> Row {
    Row { what: What::Text(view::flat(text)), age: view::age(seconds) }
}

fn picture(w: u32, h: u32, seconds: i64) -> Result<Row> {
    let pixel = |i: u32| [(i % w * 200 / w) as u8 + 40, 90, (i / w * 160 / h) as u8 + 60, 255];
    let bitmap = Bitmap::new(&Image { w, h, bgra: (0..w * h).flat_map(pixel).collect() })?;
    let scale = (PICTURE_W / w as f32).min(PICTURE_H / h as f32);
    let what = What::Picture(Some((bitmap, w as f32 * scale, h as f32 * scale)));
    Ok(Row { what, age: view::age(seconds) })
}

fn save(name: &str, view: &View) -> Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots").join(format!("clipboard-{name}.png"));
    shot::png(&path, WIDTH, view::height(view), Some(ROWS), shot::DESKTOP, |c| view::paint(view, c))
}

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let _ = std::fs::create_dir_all(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots"));
    let mut rows = vec![text(TEXTS[0], 10), picture(192, 60, 130)?, text(TEXTS[1], 600)];
    rows.extend([picture(30, 90, 4_000)?, text(TEXTS[2], 7_300), text(TEXTS[4], 90_000)]);
    rows.push(Row { what: What::Picture(None), age: view::age(400_000) });
    save("full", &View { rows, selected: 1, scrolled: (3, 25), ..View::default() })?;

    let mut field = TextField::default();
    field.set("ok");
    let rows = vec![text(TEXTS[3], 61), Row { what: What::Other, age: view::age(3_700) }];
    save("found", &View { field, rows, scrolled: (0, 2), ..View::default() })?;

    let mut field = TextField::default();
    field.set("something that was never copied, and that is too long for the field in any case");
    save("nothing", &View { field, status: Some("Nothing found"), ..View::default() })?;
    save("empty", &View { status: Some("Nothing has been copied yet"), ..View::default() })?;

    let rows = (0..VISIBLE).map(|i| text(&"W".repeat(300), i as i64 * 60)).collect();
    save("wide", &View { rows, selected: VISIBLE - 1, scrolled: (18, 25), ..View::default() })
}
