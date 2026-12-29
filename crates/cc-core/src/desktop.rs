//! Keeps a window directly in front of the desktop, behind everything else.
//!
//! Win+D and "Show desktop" do not close windows: Explorer brings the desktop in front of them. A window that is
//! merely at the bottom would be gone then. So whenever windows changed, this looks at their order and puts ours in
//! front of the desktop again, wherever that is.

use crate::fullscreen::{DESKTOP, can_be_seen, class_name};
use cc_base::{log, no_panic};
use windows::Win32::Foundation::{E_ACCESSDENIED, HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Result};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Seen {
    Ours,
    /// Another surface of ours, which may lie on the desktop too.
    Alike,
    Desktop,
    Other,
}

/// A window in front of the desktop, whether it can be seen or not.
#[derive(Clone, Copy)]
struct Front {
    hwnd: HWND,
    seen: bool,
    topmost: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Spot {
    Behind(HWND),
    /// Nothing that can be seen is between us and the desktop.
    Stay,
    /// In front of everything that is not topmost.
    Top,
}

/// Puts `hwnd` where it belongs, and shows it if `show` is set.
pub fn settle(hwnd: HWND, class: &str, show: bool) {
    let mut order = Order { ours: hwnd, class, seen: Vec::new(), front: Vec::new(), desktop: false };
    // Reports an error when `look` stops it early.
    let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut order as isize)) };
    if !show && in_place(&order.seen) {
        return;
    }
    let put = if order.desktop { put(hwnd, &order.front, show) } else { set(hwnd, HWND_BOTTOM) };
    if let Err(e) = put {
        log!("cannot put a window on the desktop: {e}");
        if show {
            // Rather too far back until windows change again than in front of a program.
            let _ = set(hwnd, HWND_BOTTOM);
        }
    }
    // On its own, so that it shows wherever it is. A window that stays hidden is never looked at again.
    if show && let Err(e) = unsafe { SetWindowPos(hwnd, None, 0, 0, 0, 0, KEEP | SWP_NOZORDER | SWP_SHOWWINDOW) } {
        log!("cannot show a window on the desktop: {e}");
    }
}

const KEEP: SET_WINDOW_POS_FLAGS = SET_WINDOW_POS_FLAGS(SWP_NOACTIVATE.0 | SWP_NOMOVE.0 | SWP_NOSIZE.0);

/// Tries the places from the desktop to the front. Windows denies the one behind a window of a program with more
/// rights than ours, even if that window is hidden.
fn put(hwnd: HWND, front: &[Front], tell: bool) -> Result<()> {
    let mut denied = Ok(());
    for spot in spots(hwnd, front) {
        let done = match spot {
            Spot::Behind(other) => set(hwnd, other),
            Spot::Stay => Ok(()),
            Spot::Top => set(hwnd, HWND_TOP),
        };
        match (done, spot) {
            (Err(e), Spot::Behind(other)) if e.code() == E_ACCESSDENIED => {
                if tell && denied.is_ok() {
                    log!("no place on the desktop behind {}, looking further in front", class_name(other));
                }
                denied = Err(e);
            }
            (done, _) => return done,
        }
    }
    denied
}

/// Where a window can go without being in front of one that can be seen, the nearest to the desktop first. `front` is
/// from front to back.
fn spots(ours: HWND, front: &[Front]) -> Vec<Spot> {
    let mut spots = Vec::new();
    for f in front.iter().rev() {
        if f.hwnd == ours {
            spots.push(Spot::Stay);
            return spots;
        }
        if f.topmost {
            // Behind it, we could become topmost too.
            break;
        }
        spots.push(Spot::Behind(f.hwnd));
        if f.seen {
            return spots;
        }
    }
    spots.push(Spot::Top);
    spots
}

fn set(hwnd: HWND, after: HWND) -> Result<()> {
    unsafe { SetWindowPos(hwnd, Some(after), 0, 0, 0, 0, KEEP) }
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
    front: Vec<Front>,
    /// Whether there is one. It is missing while Explorer restarts.
    desktop: bool,
}

unsafe extern "system" fn look(h: HWND, order: LPARAM) -> BOOL {
    no_panic(BOOL(0), || {
        // SAFETY: the `Order` in `settle`, alive for the whole EnumWindows call.
        let order = unsafe { &mut *(order.0 as *mut Order) };
        let before = order.seen.len();
        if h == order.ours {
            order.seen.push(Seen::Ours);
        } else if can_be_seen(h) {
            let class = class_name(h);
            let mut r = RECT::default();
            let _ = unsafe { GetWindowRect(h, &mut r) };
            if DESKTOP.contains(&class.as_str()) {
                order.seen.push(Seen::Desktop);
                order.desktop = true;
                return false.into();
            } else if class == order.class {
                order.seen.push(Seen::Alike);
            } else if r.right > r.left && r.bottom > r.top {
                order.seen.push(Seen::Other);
            }
        }
        let topmost = unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) } as u32 & WS_EX_TOPMOST.0 != 0;
        order.front.push(Front { hwnd: h, seen: order.seen.len() > before, topmost });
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

    fn window(n: usize) -> HWND {
        HWND(n as *mut _)
    }
    fn front(n: usize, seen: bool, topmost: bool) -> Front {
        Front { hwnd: window(n), seen, topmost }
    }

    #[test]
    fn hidden_windows_can_be_passed_but_no_visible_one() {
        let ours = window(9);
        let behind = |n| Spot::Behind(window(n));
        let program = front(1, true, false);
        let hidden = [front(2, false, false), front(3, false, false)];
        assert_eq!(spots(ours, &[program, hidden[0], hidden[1]]), [behind(3), behind(2), behind(1)]);
        assert_eq!(spots(ours, &[hidden[0], program]), [behind(1)], "never in front of the program");
        assert_eq!(spots(ours, &hidden), [behind(3), behind(2), Spot::Top]);
        assert_eq!(spots(ours, &[]), [Spot::Top]);
    }

    #[test]
    fn no_place_behind_a_topmost_window() {
        let bar = front(1, true, true);
        assert_eq!(spots(window(9), &[bar]), [Spot::Top]);
        assert_eq!(spots(window(9), &[bar, front(2, false, false)]), [Spot::Behind(window(2)), Spot::Top]);
    }

    #[test]
    fn it_stays_where_only_hidden_windows_are_behind_it() {
        let order = [front(1, true, false), front(9, true, false), front(2, false, false)];
        assert_eq!(spots(window(9), &order), [Spot::Behind(window(2)), Spot::Stay]);
    }
}
