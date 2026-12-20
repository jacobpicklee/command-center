//! Hides the taskbar for a while, then ends in the way you ask for.
//!
//! `taskbar <seconds> [--panic | --abort | --crash | --overflow | --hang | --exit | --fight] [--no-guard]`
//! `taskbar --restore`   puts the taskbar back, like `command-center --restore`
//! `taskbar`             only says it was started; this is how the guard restarts it after a crash
//!
//! The default end is a clean exit. `--fight` shows the taskbar every 100 ms from another thread.

use cc_shell::guard::{self, Guard};
use cc_shell::taskbar::{self, HiddenTaskbar};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, FindWindowW, GetMessageW, KillTimer, MSG, SW_SHOWNA, SetTimer, ShowWindowAsync,
    WM_TIMER, WS_EX_TOOLWINDOW, WS_POPUP,
};
use windows::core::{Result, w};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    if has("--guard") {
        std::process::exit(guard::run(&args));
    }
    if has("--restore") {
        return taskbar::restore();
    }
    let Some(seconds) = args.first().and_then(|a| a.parse::<u64>().ok()) else {
        cc_base::log!("example started without a time, doing nothing");
        return Ok(());
    };

    guard::install_crash_handlers();
    let window =
        unsafe { CreateWindowExW(WS_EX_TOOLWINDOW, w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None)? };
    // Declared first, so dropped last.
    let _guard = if has("--no-guard") { None } else { Some(Guard::spawn(window)?) };
    let started = Instant::now();
    let hidden = HiddenTaskbar::hide()?;
    println!("hidden after {:?}", started.elapsed());
    if has("--fight") {
        std::thread::spawn(show_it_again_and_again);
    }
    pump(window, Duration::from_secs(seconds));

    if has("--panic") {
        panic!("as asked");
    } else if has("--abort") {
        not_unwinding();
    } else if has("--crash") {
        unsafe { std::ptr::null_mut::<u32>().write_volatile(1) };
    } else if has("--overflow") {
        println!("{}", overflow(&[0; 1024]));
    } else if has("--hang") {
        std::thread::sleep(Duration::from_secs(600));
    } else if has("--exit") {
        std::process::exit(0);
    }
    println!("still hidden: {}", hidden.is_hidden());
    let started = Instant::now();
    drop(hidden);
    println!("restored after {:?}", started.elapsed());
    Ok(())
}

fn pump(window: HWND, time: Duration) {
    let mut message = MSG::default();
    unsafe {
        let timer = SetTimer(Some(window), 1, time.as_millis() as u32, None);
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            if message.message == WM_TIMER && message.hwnd == window {
                break;
            }
            DispatchMessageW(&message);
        }
        let _ = KillTimer(Some(window), timer);
    }
}

/// A panic that leaves an `extern "C"` function aborts the process without unwinding.
extern "C" fn not_unwinding() {
    panic!("as asked, in a function that cannot unwind");
}

#[allow(unconditional_recursion)]
fn overflow(data: &[u64; 1024]) -> u64 {
    let mut copy = *data;
    copy[0] += 1;
    overflow(std::hint::black_box(&copy)) + copy[1]
}

fn show_it_again_and_again() {
    loop {
        unsafe {
            // Tray hosts also create a `Shell_TrayWnd`, but nobody else has this one.
            if let Ok(bar) = FindWindowW(w!("Shell_SecondaryTrayWnd"), None) {
                let _ = ShowWindowAsync(bar, SW_SHOWNA);
            }
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}
