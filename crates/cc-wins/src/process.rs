//! Finding the window of a program that we started.

use cc_base::no_panic;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, IsHungAppWindow, IsIconic, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};
use windows::core::BOOL;

use crate::window;

/// The window a process shows to the user, if it has one by now. The topmost of several.
pub fn main_window(pid: u32) -> Option<isize> {
    struct Search {
        pid: u32,
        found: Option<isize>,
    }
    unsafe extern "system" fn look(h: HWND, search: LPARAM) -> BOOL {
        no_panic(BOOL(0), || {
            // SAFETY: `search` is the one below, alive for the whole EnumWindows call.
            let search = unsafe { &mut *(search.0 as *mut Search) };
            // One that does not react may be hidden behind its stand-in.
            let real = window::behind_ghost(h);
            if window::pid(real) == search.pid && (real != h || is_main(h)) {
                search.found = Some(real.0 as isize);
            }
            BOOL(search.found.is_none().into())
        })
    }
    let mut search = Search { pid, found: None };
    if pid != 0 {
        // Reports an error when `look` stops early.
        let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut search as isize)) };
    }
    search.found
}

/// Whether its program has not reacted for some seconds.
pub fn is_hung(hwnd: isize) -> bool {
    unsafe { IsHungAppWindow(window::hwnd(hwnd)) }.as_bool()
}

pub fn is_minimized(hwnd: isize) -> bool {
    unsafe { IsIconic(window::hwnd(hwnd)) }.as_bool()
}

/// Not a dialog, a tool window or a console, and nothing that cannot be activated: Windows itself puts such windows into
/// other programs, for the keyboard layout for example.
fn is_main(h: HWND) -> bool {
    window::is_top_level(h)
        && window::is_visible(h)
        && window::owner(h).is_none()
        && window::ex_style(h) & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 == 0
        && !matches!(window::class_name(h).as_str(), "#32770" | "ConsoleWindowClass" | "Ghost")
}
