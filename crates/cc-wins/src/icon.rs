//! A window's icon: what it says itself, else its class's, else its exe's.

use cc_base::{Image, wide};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::Shell::SHDefExtractIconW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::PCWSTR;

use crate::window;

/// How long one request may wait for an app that froze too recently to be known as hung.
const TIMEOUT_MS: u32 = 50;

/// The icon closest to `px` that the window offers; it may be another size. `None` for Store
/// apps that set no icon, whose picture belongs to the app catalog (look it up by AUMID).
pub fn icon(hwnd: isize, px: u32) -> Option<Image> {
    let h = window::hwnd(hwnd);
    let pid = window::pid(h);
    if pid == 0 {
        return None;
    }
    own_icon(h, px).or_else(|| class_icon(h, px)).or_else(|| {
        // The frame host's exe icon would be the same meaningless picture for every Store app.
        let class = window::class_name(h);
        if class == window::FRAME_CLASS {
            return None;
        }
        exe_icon(&window::identity(h, &class, pid).exe, px)
    })
}

fn own_icon(h: HWND, px: u32) -> Option<Image> {
    if unsafe { IsHungAppWindow(h) }.as_bool() {
        return None;
    }
    let order = if px > 16 { [ICON_BIG, ICON_SMALL2, ICON_SMALL] } else { [ICON_SMALL2, ICON_SMALL, ICON_BIG] };
    for which in order {
        let mut icon = 0usize;
        let sent = unsafe {
            SendMessageTimeoutW(
                h,
                WM_GETICON,
                WPARAM(which as usize),
                LPARAM(0),
                SMTO_ABORTIFHUNG | SMTO_BLOCK,
                TIMEOUT_MS,
                Some(&mut icon),
            )
        };
        if sent.0 == 0 {
            return None;
        }
        if let Some(image) = Image::from_hicon(HICON(icon as *mut _)) {
            return Some(image);
        }
    }
    None
}

fn class_icon(h: HWND, px: u32) -> Option<Image> {
    let order = if px > 16 { [GCLP_HICON, GCLP_HICONSM] } else { [GCLP_HICONSM, GCLP_HICON] };
    order.into_iter().find_map(|which| Image::from_hicon(HICON(unsafe { GetClassLongPtrW(h, which) } as *mut _)))
}

/// The icon of a program that need not run.
pub fn exe_icon(exe: &std::path::Path, px: u32) -> Option<Image> {
    if exe.as_os_str().is_empty() {
        return None;
    }
    let path = wide(&exe.to_string_lossy());
    let mut icon = HICON::default();
    let got = unsafe { SHDefExtractIconW(PCWSTR(path.as_ptr()), 0, 0, Some(&mut icon), None, px.clamp(16, 256)) };
    if got.is_err() || icon.is_invalid() {
        return None;
    }
    let image = Image::from_hicon(icon);
    unsafe {
        let _ = DestroyIcon(icon);
    }
    image
}
