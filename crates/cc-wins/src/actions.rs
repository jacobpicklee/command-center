//! Switching, minimizing and closing. Nothing here waits for the other app, and nothing joins
//! input queues with it.

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_MOUSE, SendInput};
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::window;

fn existing(hwnd: isize) -> Option<HWND> {
    let h = window::hwnd(hwnd);
    unsafe { IsWindow(Some(h)) }.as_bool().then_some(h)
}

/// Posts a system command, as the window's own title bar would. Windows refuses the post to
/// elevated apps.
fn command(h: HWND, command: u32) -> bool {
    unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(command as usize), LPARAM(0)) }.is_ok()
}

fn show(h: HWND, how: SHOW_WINDOW_CMD) {
    unsafe {
        let _ = ShowWindowAsync(h, how);
    }
}

/// Brings a window to the front with the keyboard focus, restoring it if minimized.
pub fn activate(hwnd: isize) {
    let Some(h) = existing(hwnd) else { return };
    let target = match window::ghost_of(h) {
        // Hung: only the stand-in reacts, and the app takes over its state when it recovers.
        Some(ghost) => {
            if unsafe { IsIconic(ghost) }.as_bool() {
                command(ghost, SC_RESTORE);
            }
            ghost
        }
        None => {
            if unsafe { IsIconic(h) }.as_bool() && !command(h, SC_RESTORE) {
                show(h, SW_RESTORE);
            }
            // An open dialog takes the focus, not the window behind it.
            let popup = unsafe { GetLastActivePopup(h) };
            if window::is_visible(popup) { popup } else { h }
        }
    };

    let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS;
    unsafe {
        let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, flags);
    }
    if !to_front(target) {
        // Windows only lets the process that had the last input change the foreground. An empty
        // mouse move counts, moves nothing and leaves no key state.
        let input = [INPUT { r#type: INPUT_MOUSE, ..Default::default() }];
        unsafe { SendInput(&input, size_of::<INPUT>() as i32) };
        to_front(target);
    }
}

fn to_front(h: HWND) -> bool {
    unsafe { SetForegroundWindow(h).as_bool() && GetForegroundWindow() == h }
}

pub fn minimize(hwnd: isize) {
    let Some(h) = existing(hwnd) else { return };
    let target = window::ghost_of(h).unwrap_or(h);
    if !command(target, SC_MINIMIZE) {
        show(target, SW_MINIMIZE);
    }
}

/// Asks the window to close, as its close button does. Elevated apps may not be reachable.
pub fn close(hwnd: isize) {
    let Some(h) = existing(hwnd) else { return };
    if !command(h, SC_CLOSE) {
        cc_base::log!("cannot close window {hwnd:#x}: access refused");
    }
}
