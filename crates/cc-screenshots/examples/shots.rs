//! Pictures of every state, with invented data: `cargo run -p cc-screenshots --example shots`

use cc_core::{Bitmap, Image, PxRect, Result, shot};
use cc_screenshots::view::{self, LABEL_H, NOTE, NOTE_H, NOTE_W, Note};
use cc_screenshots::{show, thumb};
use std::path::{Path, PathBuf};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

fn main() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
    let _ = std::fs::create_dir_all(dir());
    let saved = |w: i32, h: i32| -> Result<Note> {
        let small = thumb(&desktop(w, h).bgra, w, h, view::THUMB_W as i32, view::THUMB_H as i32);
        let small = small.ok_or_else(windows::core::Error::empty)?;
        Ok(Note {
            thumb: Some((Bitmap::new(&small)?, small.w as f32, small.h as f32)),
            title: "Screenshot saved".into(),
            detail: format!("{}, also copied", view::size(w, h)),
            failed: false,
        })
    };
    note("saved", false, &saved(1280, 720)?)?;
    note("hover", true, &saved(1280, 720)?)?;
    note("tall", false, &saved(300, 900)?)?;
    note("flat", false, &saved(1500, 12)?)?;
    let why = "Not saved: There is not enough space on the disk, and this goes on for longer than anybody would read";
    let title = "Only on the clipboard".into();
    note("not-saved", false, &Note { title, detail: why.into(), failed: true, ..saved(1280, 720)? })?;
    let (title, detail) = ("No screenshot".into(), "The handle is invalid.".into());
    note("failed", false, &Note { thumb: None, title, detail, failed: true })?;

    let text = view::size(12340, 5678);
    let path = dir().join("screenshots-label.png");
    shot::png(&path, view::label_width(&text), LABEL_H, None, shot::DESKTOP, |c| view::label(&text, c))?;

    let rect = PxRect::new(0, 0, 640, 360);
    let from = desktop(rect.w, rect.h);
    let mut to = Image { bgra: vec![0; from.bgra.len()], ..from };
    show(&mut to.bgra, &from.bgra, rect, PxRect::new(180, 90, 300, 160), rect);
    shot::write_png(&dir().join("screenshots-picking.png"), &to)
}

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots")
}

fn note(name: &str, hover: bool, note: &Note) -> Result<()> {
    let path = dir().join(format!("screenshots-{name}.png"));
    shot::png(&path, NOTE_W, NOTE_H, hover.then_some(NOTE), shot::DESKTOP, |c| view::note(note, c))
}

/// Something with a background and two windows.
fn desktop(w: i32, h: i32) -> Image {
    let inside = |x: i32, y: i32, l: i32, t: i32, r: i32, b: i32| {
        (w * l / 100..w * r / 100).contains(&x) && (h * t / 100..h * b / 100).contains(&y)
    };
    let pixel = |x: i32, y: i32| match () {
        () if inside(x, y, 30, 25, 75, 30) => [90, 60, 50, 255],
        () if inside(x, y, 30, 25, 75, 70) => [235, 240, 240, 255],
        () if inside(x, y, 8, 12, 50, 85) => [60, 45, 40, 255],
        () => [(150 + 60 * y / h) as u8, (110 + 40 * x / w) as u8, 90, 255],
    };
    let bgra = (0..h).flat_map(|y| (0..w).flat_map(move |x| pixel(x, y))).collect();
    Image { w: w as u32, h: h as u32, bgra }
}
