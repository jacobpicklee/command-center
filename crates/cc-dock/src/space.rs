//! When the Windows taskbar has given up its space. `HiddenTaskbar::hide` only starts that, and nothing
//! tells when it is done. These functions block, for a worker.

use cc_core::{Monitor, PxRect, Result};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{
    ABE_BOTTOM, ABM_GETSTATE, ABM_NEW, ABM_QUERYPOS, ABM_REMOVE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage,
};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WM_APP, WS_EX_TOOLWINDOW, WS_POPUP};
use windows::core::w;

/// If Explorer refuses, `HiddenTaskbar` gives up by itself within about 8 seconds, so wait a little longer.
const PATIENCE: Duration = Duration::from_secs(12);
/// The other taskbars follow the main one within a second or two.
const PATIENCE_FOR_OTHERS: Duration = Duration::from_secs(4);
const EVERY: Duration = Duration::from_millis(20);

/// Until the main taskbar agrees to go. Explorer frees its space only half a second later, and a bar that
/// takes over in between keeps maximized windows still.
pub fn wait_for_main() {
    let start = Instant::now();
    while start.elapsed() < PATIENCE {
        let mut data = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, ..Default::default() };
        if unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data) } as u32 & ABS_AUTOHIDE != 0 {
            return;
        }
        std::thread::sleep(EVERY);
    }
}

/// Calls `free` for each monitor once a new bar would no longer be pushed up by the taskbar there, which is
/// later than its space counts as free. Gives up on monitors where something else is at the bottom.
pub fn wait_for_others(mut monitors: Vec<Monitor>, free: impl Fn(PxRect)) {
    let probe = match Probe::new() {
        Ok(probe) => probe,
        Err(e) => return cc_core::log!("asking for the space: {e}"),
    };
    let start = Instant::now();
    while !monitors.is_empty() && start.elapsed() < PATIENCE_FOR_OTHERS {
        monitors.retain(|m| {
            let is_free = probe.reaches_bottom(m.rect);
            if is_free {
                free(m.rect);
            }
            !is_free
        });
        std::thread::sleep(EVERY);
    }
}

/// A bar that never takes any space. Explorer only answers registered ones.
struct Probe(HWND);

impl Probe {
    fn new() -> Result<Probe> {
        unsafe {
            let hwnd =
                CreateWindowExW(WS_EX_TOOLWINDOW, w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None)?;
            let probe = Probe(hwnd);
            SHAppBarMessage(ABM_NEW, &mut probe.data());
            Ok(probe)
        }
    }

    fn reaches_bottom(&self, monitor: PxRect) -> bool {
        let mut data = self.data();
        data.uEdge = ABE_BOTTOM;
        data.rc = PxRect { y: monitor.bottom() - 1, h: 1, ..monitor }.into();
        unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
        data.rc.bottom == monitor.bottom()
    }

    fn data(&self) -> APPBARDATA {
        let size = size_of::<APPBARDATA>() as u32;
        // The window ignores what Explorer sends to it.
        APPBARDATA { cbSize: size, hWnd: self.0, uCallbackMessage: WM_APP, ..Default::default() }
    }
}

impl Drop for Probe {
    fn drop(&mut self) {
        unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut self.data());
            let _ = DestroyWindow(self.0);
        }
    }
}
