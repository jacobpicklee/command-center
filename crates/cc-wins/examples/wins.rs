//! `cargo run -p cc-wins --example wins -- [seconds]`: the current list, then every change.
//! Read only: it never touches a window.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use cc_wins::{Tracker, Win};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;

fn main() -> windows::core::Result<()> {
    let seconds: u64 = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(10);
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;

    let changed = Arc::new(AtomicBool::new(false));
    let flag = changed.clone();
    let started = Instant::now();
    let tracker = Tracker::start(Arc::new(move |()| flag.store(true, Ordering::Relaxed)))?;
    println!("listed in {:?}", started.elapsed());
    let mut shown = tracker.windows();
    let mut active = tracker.active();
    for w in &shown {
        print("  ", w, active);
    }

    let end = Instant::now() + Duration::from_secs(seconds);
    while let Some(left) = end.checked_duration_since(Instant::now()) {
        let mut msg = MSG::default();
        unsafe {
            MsgWaitForMultipleObjects(None, false, left.as_millis() as u32, QS_ALLINPUT);
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        if !changed.swap(false, Ordering::Relaxed) {
            continue;
        }
        let now = tracker.windows();
        println!("-- {:.1}s", started.elapsed().as_secs_f32());
        for w in shown.iter().filter(|w| !now.iter().any(|n| n.hwnd == w.hwnd)) {
            println!("  gone {:#x} {}", w.hwnd, w.title);
        }
        for w in &now {
            if !shown.contains(w) || (tracker.active() != active && tracker.active() == Some(w.hwnd)) {
                print("  ", w, tracker.active());
            }
        }
        if tracker.active().is_none() && active.is_some() {
            println!("  nothing active");
        }
        shown = now;
        active = tracker.active();
    }
    Ok(())
}

fn print(indent: &str, w: &Win, active: Option<isize>) {
    let mut marks = String::new();
    for (on, mark) in [(active == Some(w.hwnd), " [active]"), (w.minimized, " [min]"), (w.flashing, " [flash]")] {
        if on {
            marks.push_str(mark);
        }
    }
    println!("{indent}{:#x}{marks} {:?}", w.hwnd, w.title);
    println!("{indent}    exe={} aumid={:?} monitor={:#x}", w.exe.display(), w.aumid, w.monitor);
}
