//! Reserves space at the bottom of the main screen while our tray stands in front, first from this process and
//! then from another one: `cargo run -p cc-tray --example app_bar`. Hold the desktop lock.

use cc_tray::Tray;
use std::sync::Arc;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

fn main() -> windows::core::Result<()> {
    if std::env::args().any(|a| a == "child") {
        return reserve("another program");
    }
    println!("without tray: {}", questions());
    let tray = Tray::start(Arc::new(|()| {}))?;
    std::thread::sleep(Duration::from_millis(1500));
    println!("with tray:    {}", questions());
    reserve("this program")?;
    let child = std::process::Command::new(std::env::current_exe()?).arg("child").status()?;
    println!("child: {child}");
    drop(tray);
    println!("tray gone:    {}", questions());
    reserve("without a tray")
}

/// What other programs ask for before they place a popup.
fn questions() -> String {
    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
    let state = unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) };
    let found = unsafe { SHAppBarMessage(ABM_GETTASKBARPOS, &mut data) };
    format!("state {state}, taskbar {found} edge {} {:?}", data.uEdge, data.rc)
}

fn work() -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some((&raw mut r).cast()), Default::default()) };
    r
}

fn reserve(who: &str) -> windows::core::Result<()> {
    let window = unsafe {
        let style = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        CreateWindowExW(style, w!("STATIC"), w!("cc app bar"), WS_POPUP, 0, 0, 1, 1, None, None, None, None)
    }?;
    let screen = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let before = work();
    let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: window, ..Default::default() };
    let added = unsafe { SHAppBarMessage(ABM_NEW, &mut data) };
    data.uEdge = ABE_BOTTOM;
    data.rc = RECT { left: 0, top: screen.1 - 30, right: screen.0, bottom: screen.1 };
    unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
    let offered = data.rc;
    data.rc.top = data.rc.bottom - 30;
    unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) };
    pump(window, 500);
    let during = work();
    unsafe { SHAppBarMessage(ABM_REMOVE, &mut data) };
    pump(window, 500);
    let gained = before.bottom - during.bottom;
    println!("{who}: new {added}, offered {offered:?}, reserved {gained}, back {}", work() == before);
    unsafe { DestroyWindow(window) }
}

fn pump(_: HWND, ms: u64) {
    let end = std::time::Instant::now() + Duration::from_millis(ms);
    while std::time::Instant::now() < end {
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            unsafe { DispatchMessageW(&msg) };
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}
