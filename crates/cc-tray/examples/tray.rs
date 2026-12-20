//! Shows what arrives: `cargo run -p cc-tray --example tray -- [seconds] [test]`.
//! Close command-center first: only one tray can stand in front. With `test`, the icons of `--example icon` get hovered and clicked.

use cc_tray::{Button, Tray};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;
use windows::Win32::Foundation::POINT;

fn main() -> windows::core::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let seconds = args.first().and_then(|a| a.parse().ok()).unwrap_or(10);
    let changes = Arc::new(AtomicU32::new(0));
    let count = changes.clone();
    let tray = Tray::start(Arc::new(move |()| _ = count.fetch_add(1, Ordering::Relaxed)))?;
    if args.iter().any(|a| a == "test") {
        std::thread::sleep(Duration::from_secs(2));
        test_clicks(&tray);
    }
    std::thread::sleep(Duration::from_secs(seconds));
    let icons = tray.icons();
    for i in &icons {
        println!("{:<32} v{} {:>3}x{:<3} {:016x} {:?}", i.exe, i.version, i.image.w, i.image.h, i.key, i.tip);
    }
    println!("{} icons, {} changes in {seconds} s", icons.len(), changes.load(Ordering::Relaxed));
    Ok(())
}

fn test_clicks(tray: &Tray) {
    let at = POINT { x: -300, y: 23 };
    for icon in tray.icons().iter().filter(|i| i.exe == "icon.exe") {
        tray.hover(icon.key, at);
        tray.hover(icon.key, at);
        tray.leave();
        for button in [Button::Left, Button::DoubleLeft, Button::Right, Button::Middle] {
            tray.click(icon.key, button, at);
        }
    }
}
