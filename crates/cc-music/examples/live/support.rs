//! The desktop lock, our windows and process counters.

use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX};
use windows::Win32::System::Threading::{
    GR_GDIOBJECTS, GR_USEROBJECTS, GetCurrentProcess, GetGuiResources, GetProcessHandleCount,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_KEYDOWN, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MOUSEMOVE,
};
use windows::core::w;

fn lock() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/live-desktop.lock")
}

/// Only one run at a time may disturb the desktop, and for at most a minute.
pub struct DesktopLock;

impl DesktopLock {
    pub fn take() -> DesktopLock {
        if std::fs::create_dir(lock()).is_err() {
            eprintln!("someone else holds the desktop lock");
            std::process::exit(3);
        }
        std::thread::spawn(|| {
            sleep(Duration::from_secs(58));
            eprintln!("out of time");
            drop(DesktopLock);
            std::process::exit(2);
        });
        DesktopLock
    }
}

impl Drop for DesktopLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir(lock());
    }
}

fn hwnd(window: isize) -> HWND {
    HWND(window as *mut _)
}

/// Our visible panels, as numbers because handles cannot cross threads.
pub fn panels() -> Vec<isize> {
    let mut found = Vec::new();
    let mut last = None;
    while let Ok(hwnd) = unsafe { FindWindowExW(None, last, w!("CommandCenterSurface"), None) } {
        last = Some(hwnd);
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == std::process::id() && unsafe { IsWindowVisible(hwnd) }.as_bool() {
            found.push(hwnd.0 as isize);
        }
    }
    found
}

/// In physical pixels.
pub fn size(window: isize) -> (i32, i32) {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(hwnd(window), &mut r) };
    (r.right - r.left, r.bottom - r.top)
}

// Messages go straight to our own window, so nothing else can get them.

pub fn click(window: isize, x: f32, y: f32) {
    let at = (x as i32 & 0xffff) | ((y as i32) << 16);
    for message in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
        let _ = unsafe { PostMessageW(Some(hwnd(window)), message, WPARAM(0), LPARAM(at as isize)) };
    }
}

pub fn escape(window: isize) {
    let _ = unsafe { PostMessageW(Some(hwnd(window)), WM_KEYDOWN, WPARAM(0x1B), LPARAM(0)) };
}

pub fn usage() -> String {
    unsafe {
        let process = GetCurrentProcess();
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of_val(&m) as u32;
        let _ = GetProcessMemoryInfo(process, (&raw mut m).cast(), size);
        let mut handles = 0;
        let _ = GetProcessHandleCount(process, &mut handles);
        let (gdi, user) = (GetGuiResources(process, GR_GDIOBJECTS), GetGuiResources(process, GR_USEROBJECTS));
        let private = m.PrivateUsage as f32 / 1048576.0;
        format!("{private:5.1} MB, {handles} handles, {gdi} GDI, {user} user")
    }
}
