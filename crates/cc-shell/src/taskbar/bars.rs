//! Finding, showing and asking Explorer's taskbar windows.

use cc_base::from_wide;
use std::thread::sleep;
use std::time::Duration;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Shell::{ABM_GETSTATE, ABM_SETSTATE, APPBARDATA, SHAppBarMessage};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible, SHOW_WINDOW_CMD, SW_HIDE, SW_SHOWNA,
    ShowWindowAsync,
};
use windows::core::{Owned, PCWSTR, PWSTR, w};

const MAIN: PCWSTR = w!("Shell_TrayWnd");
const SECONDARY: PCWSTR = w!("Shell_SecondaryTrayWnd");

/// The primary taskbar. `None` while Explorer is not running.
pub fn main() -> Option<HWND> {
    of_class(MAIN).into_iter().next()
}

pub fn all() -> Vec<HWND> {
    let mut bars = of_class(MAIN);
    bars.extend(of_class(SECONDARY));
    bars
}

/// Tray hosts, ours included, create their own `Shell_TrayWnd`, so the owner has to be Explorer.
fn of_class(class: PCWSTR) -> Vec<HWND> {
    let mut found = Vec::new();
    let mut after = None;
    // The limit is for windows changing order while we walk them.
    for _ in 0..64 {
        let Ok(hwnd) = (unsafe { FindWindowExW(None, after, class, None) }) else { break };
        if !found.contains(&hwnd) && is_explorer(thread_of(hwnd).0) {
            found.push(hwnd);
        }
        after = Some(hwnd);
    }
    found
}

/// Whether a window is of a taskbar class, whoever owns it.
pub fn is_bar(hwnd: HWND) -> bool {
    let mut buf = [0u16; 32];
    let len = unsafe { GetClassNameW(hwnd, &mut buf) }.max(0) as usize;
    let class = buf.get(..len).unwrap_or_default();
    unsafe { class == MAIN.as_wide() || class == SECONDARY.as_wide() }
}

/// Process and thread ids of a window, 0 if it is gone.
pub fn thread_of(hwnd: HWND) -> (u32, u32) {
    let mut pid = 0;
    let tid = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    (pid, tid)
}

fn is_explorer(pid: u32) -> bool {
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else { return false };
    let process = unsafe { Owned::new(process) };
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe { QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) };
    ok.is_ok() && from_wide(&buf).to_ascii_lowercase().ends_with("\\explorer.exe")
}

pub fn visible(hwnd: HWND) -> bool {
    unsafe { IsWindowVisible(hwnd) }.as_bool()
}

/// Async, so a frozen Explorer cannot freeze us.
pub fn hide(hwnd: HWND) {
    post(hwnd, SW_HIDE);
}

/// Asks for every taskbar to be shown, also those that look visible: a request to hide one may still be
/// on its way, and Explorer handles them in order.
pub fn show_all() {
    all().into_iter().for_each(|b| post(b, SW_SHOWNA));
}

pub fn wait_until_shown() -> bool {
    wait_for(|| all().into_iter().all(visible))
}

fn post(hwnd: HWND, how: SHOW_WINDOW_CMD) {
    unsafe {
        let _ = ShowWindowAsync(hwnd, how);
    }
}

pub fn state() -> u32 {
    app_bar(ABM_GETSTATE, 0) as u32
}

/// Sets auto-hide and always-on-top. Explorer saves this, so it outlives us and a reboot.
pub fn set_state(state: u32) -> bool {
    app_bar(ABM_SETSTATE, state);
    wait_for(|| self::state() == state)
}

fn app_bar(message: u32, state: u32) -> usize {
    let mut data =
        APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, lParam: LPARAM(state as isize), ..Default::default() };
    data.hWnd = main().unwrap_or_default();
    unsafe { SHAppBarMessage(message, &mut data) }
}

/// Up to three seconds, for an Explorer that is busy.
fn wait_for(done: impl Fn() -> bool) -> bool {
    (0..300).any(|_| {
        done() || {
            sleep(Duration::from_millis(10));
            false
        }
    })
}
