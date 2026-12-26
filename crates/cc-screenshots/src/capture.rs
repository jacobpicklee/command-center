//! Copies the screen with GDI, and finds the windows on it. For a worker: a copy of every monitor takes tens of
//! milliseconds.

use crate::pixels;
use cc_core::{Dib, Monitor, PxRect, Result};
use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{BitBlt, GetDC, HDC, ReleaseDC, SRCCOPY};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetClassNameW, GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible,
    WS_EX_TRANSPARENT,
};
use windows::core::BOOL;

/// A copy of one part of the desktop.
pub struct Shot {
    pub rect: PxRect,
    pub dib: Dib,
}

struct Screen(HDC);

impl Drop for Screen {
    fn drop(&mut self) {
        unsafe { ReleaseDC(None, self.0) };
    }
}

/// What is on the screen inside `area` now. Places without a monitor stay black.
pub fn capture(area: PxRect, monitors: &[Monitor]) -> Result<Shot> {
    let mut dib = Dib::new(area.w, area.h)?;
    let screen = Screen(unsafe { GetDC(None) });
    for part in monitors.iter().filter_map(|m| pixels::overlap(m.rect, area)) {
        let (x, y) = (part.x - area.x, part.y - area.y);
        unsafe { BitBlt(dib.dc, x, y, part.w, part.h, Some(screen.0), part.x, part.y, SRCCOPY) }?;
    }
    pixels::make_solid(dib.bytes_mut());
    Ok(Shot { rect: area, dib })
}

/// The visible windows from front to back, without their shadows.
pub fn windows() -> Vec<PxRect> {
    unsafe extern "system" fn add(hwnd: HWND, list: LPARAM) -> BOOL {
        cc_base::no_panic((), || {
            let list = unsafe { &mut *(list.0 as *mut Vec<PxRect>) };
            list.extend(frame(hwnd).filter(|_| can_be_picked(hwnd)));
        });
        true.into()
    }
    let mut list = Vec::new();
    let _ = unsafe { EnumWindows(Some(add), LPARAM(&raw mut list as isize)) };
    list
}

/// Not the desktop itself, and nothing the user sees through.
fn can_be_picked(hwnd: HWND) -> bool {
    let mut class = [0; 32];
    let length = unsafe { GetClassNameW(hwnd, &mut class) }.max(0) as usize;
    let class = String::from_utf16_lossy(&class[..length]);
    let style = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
    style & WS_EX_TRANSPARENT.0 == 0 && !matches!(class.as_str(), "Progman" | "WorkerW")
}

/// Where a window is, or `None` if nothing of it can be seen.
pub fn frame(hwnd: HWND) -> Option<PxRect> {
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() {
            return None;
        }
        // Windows of other virtual desktops and sleeping Store apps count as visible, but are cloaked.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast::<c_void>(), 4);
        if cloaked != 0 {
            return None;
        }
        let mut rect = RECT::default();
        let size = size_of::<RECT>() as u32;
        // The plain rectangle includes borders nobody sees.
        if DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, (&raw mut rect).cast::<c_void>(), size).is_err() {
            GetWindowRect(hwnd, &mut rect).ok()?;
        }
        Some(PxRect::from(rect)).filter(|r| r.w > 0 && r.h > 0)
    }
}
