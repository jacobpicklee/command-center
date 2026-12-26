//! Keeps a window directly in front of the desktop, behind everything else.
//!
//! Win+D and "Show desktop" do not close windows: Explorer brings the desktop in front of them. A window that is
//! merely at the bottom would be gone then. So whenever windows changed, this looks at their order and puts ours in
//! front of the desktop again, wherever that is.

use crate::fullscreen::{DESKTOP, can_be_seen, class_name};
use cc_base::{log, no_panic};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    Ours,
    /// Another surface of ours, which may lie on the desktop too.
    Alike,
    Desktop,
    Other,
}

/// Puts `hwnd` where it belongs, and shows it if `show` is set.
pub fn settle(hwnd: HWND, class: &str, show: bool) {
    let mut order = Order { ours: hwnd, class, seen: Vec::new(), desktop: None };
    // Reports an error when `look` stops it early.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut order as isize)) };
    if !show && in_place(&order.seen) {
        return;
    }
    let after = match order.desktop {
        // Without a window in front of the desktop, the desktop is the first of all.
        Some(desktop) => unsafe { GetWindow(desktop, GW_HWNDPREV) }.unwrap_or(HWND_TOP),
        None => HWND_BOTTOM,
    };
    let mut flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
    if show {
        flags |= SWP_SHOWWINDOW;
    }
    if after == hwnd {
        flags |= SWP_NOZORDER;
    }
    if let Err(e) = unsafe { SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, flags) } {
        log!("cannot put a window on the desktop: {e}");
    }
}

/// `seen` is what can be seen from the front down to the desktop.
fn in_place(seen: &[Seen]) -> bool {
    let from_us = seen.iter().skip_while(|s| **s != Seen::Ours);
    from_us.skip(1).find(|s| **s != Seen::Alike) == Some(&Seen::Desktop)
}

struct Order<'a> {
    ours: HWND,
    /// Of our own surfaces.
    class: &'a str,
    seen: Vec<Seen>,
    desktop: Option<HWND>,
}

unsafe extern "system" fn look(h: HWND, order: LPARAM) -> BOOL {
    no_panic(BOOL(0), || {
        // SAFETY: the `Order` in `settle`, alive for the whole EnumWindows call.
        let order = unsafe { &mut *(order.0 as *mut Order) };
        if h == order.ours {
            order.seen.push(Seen::Ours);
        } else if can_be_seen(h) {
            let class = class_name(h);
            let mut r = RECT::default();
            let _ = unsafe { GetWindowRect(h, &mut r) };
            if DESKTOP.contains(&class.as_str()) {
                order.seen.push(Seen::Desktop);
                order.desktop = Some(h);
                return false.into();
            } else if class == order.class {
                order.seen.push(Seen::Alike);
            } else if r.right > r.left && r.bottom > r.top {
                order.seen.push(Seen::Other);
            }
        }
        true.into()
    })
}

#[cfg(test)]
mod tests {
    use super::Seen::{Alike, Desktop, Other, Ours};
    use super::*;

    #[test]
    fn directly_in_front_of_the_desktop() {
        assert!(in_place(&[Other, Other, Ours, Desktop]));
        assert!(in_place(&[Other, Ours, Alike, Alike, Desktop]), "widgets do not push each other around");
        assert!(in_place(&[Ours, Desktop]));
        assert!(in_place(&[Alike, Other, Ours, Desktop]), "a panel of ours in front of everything, such as Alt+Tab");
    }

    #[test]
    fn behind_the_desktop_or_in_front_of_a_program() {
        assert!(!in_place(&[Other, Desktop]), "Win+D: the search ends at the desktop and has not met us");
        assert!(!in_place(&[Ours, Other, Desktop]), "the desktop went back and left us in front");
        assert!(!in_place(&[Ours, Alike, Other, Desktop]));
        assert!(!in_place(&[Ours, Other]), "no desktop while Explorer restarts");
        assert!(!in_place(&[]));
    }
}
