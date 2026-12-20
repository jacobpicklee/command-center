//! The messages an icon's owner expects for mouse actions.

use crate::Button;
use crate::icons::Icon;
use crate::owner;
use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::NIN_SELECT;
use windows::Win32::UI::WindowsAndMessaging::{
    SendNotifyMessageW, WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
    WM_RBUTTONDOWN, WM_RBUTTONUP,
};

/// The parts of an icon needed to reach its owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub hwnd: u32,
    pub pid: u32,
    uid: u32,
    callback: u32,
    pub version: u32,
}

impl From<&Icon> for Target {
    fn from(i: &Icon) -> Target {
        Target { hwnd: i.hwnd, pid: i.owner.pid, uid: i.uid, callback: i.callback, version: i.version }
    }
}

impl Target {
    /// Does not wait for the owner, which may be busy or hung.
    pub fn send(&self, event: u32, at: POINT) {
        if self.callback != 0 {
            let (w, l) = encode(self.version, self.uid, event, at);
            let _ = unsafe { SendNotifyMessageW(owner::hwnd(self.hwnd), self.callback, w, l) };
        }
    }
}

/// What Explorer sends for a click. The down and up of the first click come before `DoubleLeft`.
pub fn events(version: u32, button: Button) -> &'static [u32] {
    match (button, version >= 3) {
        (Button::Left, false) => &[WM_LBUTTONDOWN, WM_LBUTTONUP],
        (Button::Left, true) => &[WM_LBUTTONDOWN, WM_LBUTTONUP, NIN_SELECT],
        (Button::Right, false) => &[WM_RBUTTONDOWN, WM_RBUTTONUP],
        (Button::Right, true) => &[WM_RBUTTONDOWN, WM_RBUTTONUP, WM_CONTEXTMENU],
        (Button::Middle, _) => &[WM_MBUTTONDOWN, WM_MBUTTONUP],
        (Button::DoubleLeft, _) => &[WM_LBUTTONDBLCLK, WM_LBUTTONUP],
    }
}

/// Version 4 carries the position, and only 16 bits of the icon's number. Older ones carry the whole number,
/// and the app asks for the cursor position itself.
pub fn encode(version: u32, uid: u32, event: u32, at: POINT) -> (WPARAM, LPARAM) {
    if version >= 4 {
        (WPARAM(pack(at.x, at.y) as usize), LPARAM(pack(event as i32, uid as i32) as isize))
    } else {
        (WPARAM(uid as usize), LPARAM(event as isize))
    }
}

/// `MAKELONG`: coordinates left of or above the primary monitor are negative and keep their low 16 bits.
pub fn pack(low: i32, high: i32) -> u32 {
    (low as u32 & 0xFFFF) | (high as u32) << 16
}

#[cfg(test)]
mod tests {
    use super::*;
    const AT: POINT = POINT { x: -1070, y: 25 };

    #[test]
    fn version_4_carries_position_and_short_id() {
        let (w, l) = encode(4, 0x1_0007, WM_CONTEXTMENU, AT);
        assert_eq!(w.0 as u16 as i16, -1070);
        assert_eq!((w.0 >> 16) as u16 as i16, 25);
        assert_eq!(w.0 >> 32, 0);
        assert_eq!(l.0, 0x0007_007B);
    }

    #[test]
    fn older_versions_carry_the_whole_id() {
        for version in [0, 3] {
            assert_eq!(encode(version, 0x1_0007, WM_RBUTTONUP, AT), (WPARAM(0x1_0007), LPARAM(0x205)));
        }
    }

    #[test]
    fn select_and_context_menu_start_at_version_3() {
        assert_eq!(events(0, Button::Left), [0x201, 0x202]);
        assert_eq!(events(0, Button::Right), [0x204, 0x205]);
        for version in [3, 4] {
            assert_eq!(events(version, Button::Left), [0x201, 0x202, 0x400]);
            assert_eq!(events(version, Button::Right), [0x204, 0x205, 0x7B]);
        }
    }
}
