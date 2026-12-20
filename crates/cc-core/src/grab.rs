//! Takes the keyboard, also when Windows refuses to give it.
//!
//! While Windows Search is open, only a window that is clicked gets the keyboard. So put a tiny window
//! that nobody can see in a corner of the screen, click it, and let it pass the keyboard on. The
//! pointer goes back where it was within the same batch of input.

use crate::monitor::{Monitor, primary};
use cc_base::{log, no_panic};
use std::sync::Once;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_MOUSE, MOUSE_EVENT_FLAGS, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput, SetFocus, VK_LBUTTON,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

const CLASS: PCWSTR = w!("CommandCenterGrab");
const SIZE: i32 = 4;
/// Where in the window to click.
const MIDDLE: i32 = SIZE / 2;

/// `to` is a visible window of this thread.
pub(crate) fn keyboard(to: HWND) {
    ask(to);
    if unsafe { GetForegroundWindow() } != to
        && let Err(e) = click_for(to)
    {
        log!("cannot take the keyboard: {e}");
    }
}

/// Windows refuses unless our process had the last input, so send an empty one.
fn ask(to: HWND) {
    unsafe {
        let nothing = INPUT { r#type: INPUT_MOUSE, ..Default::default() };
        SendInput(&[nothing], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(to);
        let _ = SetFocus(Some(to));
    }
}

/// A refused window is still the active one of our thread, so it hears that it lost the keyboard to
/// the window we click. That is no reason to close.
pub(crate) fn is_passing(to: HWND) -> bool {
    let mut name = [0; 32];
    let len = unsafe { GetClassNameW(to, &mut name) }.max(0) as usize;
    name[..len] == *unsafe { CLASS.as_wide() }
}

fn click_for(to: HWND) -> Result<()> {
    register_class();
    let Some(Monitor { rect: screen, .. }) = primary() else { return Ok(()) };
    unsafe {
        // The user is dragging something; our click would drop it.
        if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0 {
            return Ok(());
        }
        let style = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
        let module = GetModuleHandleW(None)?;
        let hwnd =
            CreateWindowExW(style, CLASS, None, WS_POPUP, 0, 0, SIZE, SIZE, None, None, Some(module.into()), None)?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, to.0 as isize);
        // In case the click goes elsewhere.
        SetTimer(Some(hwnd), 1, 500, None);
        SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA)?;

        let (right, bottom) = (screen.right() - SIZE, screen.bottom() - SIZE);
        for (x, y) in [(screen.x, screen.y), (right, screen.y), (screen.x, bottom), (right, bottom)] {
            SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
            let spot = POINT { x: x + MIDDLE, y: y + MIDDLE };
            if WindowFromPoint(spot) == hwnd {
                return click(spot);
            }
        }
    }
    Ok(())
}

fn click(spot: POINT) -> Result<()> {
    let mut was = POINT::default();
    unsafe { GetCursorPos(&mut was)? };
    let input = [
        mouse(Some(spot), MOUSEEVENTF_LEFTDOWN),
        mouse(None, MOUSEEVENTF_LEFTUP),
        mouse(Some(was), MOUSE_EVENT_FLAGS(0)),
    ];
    unsafe { SendInput(&input, size_of::<INPUT>() as i32) };
    Ok(())
}

/// A mouse event, after moving the pointer to a point on the desktop if there is one.
fn mouse(to: Option<POINT>, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    let mut mi = MOUSEINPUT { dwFlags: flags, ..Default::default() };
    if let Some(to) = to {
        let of = |index| unsafe { GetSystemMetrics(index) };
        mi.dx = scaled(to.x - of(SM_XVIRTUALSCREEN), of(SM_CXVIRTUALSCREEN));
        mi.dy = scaled(to.y - of(SM_YVIRTUALSCREEN), of(SM_CYVIRTUALSCREEN));
        mi.dwFlags |= MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK;
    }
    INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } }
}

/// A pixel as Windows wants it, in 65536ths of the desktop. Windows rounds down, so round up here.
fn scaled(pixel: i32, size: i32) -> i32 {
    let size = size.max(1) as i64;
    ((pixel as i64 * 65536 + size - 1) / size) as i32
}

fn register_class() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| unsafe {
        let class = WNDCLASSW {
            lpfnWndProc: Some(procedure),
            hInstance: GetModuleHandleW(None).map(Into::into).unwrap_or_default(),
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassW(&class);
    });
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let ours = || unsafe {
        match msg {
            // The right button is the left one for people who swapped them.
            WM_LBUTTONDOWN | WM_RBUTTONDOWN => {
                let to = HWND(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut _);
                if IsWindowVisible(to).as_bool() {
                    ask(to);
                }
                let _ = DestroyWindow(hwnd);
            }
            WM_TIMER => drop(DestroyWindow(hwnd)),
            _ => return None,
        }
        Some(LRESULT(0))
    };
    no_panic(None, ours).unwrap_or_else(|| unsafe { DefWindowProcW(hwnd, msg, wp, lp) })
}

#[cfg(test)]
mod tests {
    use super::scaled;

    #[test]
    fn every_pixel_comes_back_exactly() {
        for size in [1080, 1920, 2560, 5560] {
            for pixel in 0..size {
                assert_eq!(scaled(pixel, size) as i64 * size as i64 / 65536, pixel as i64, "{pixel} of {size}");
            }
        }
    }
}
