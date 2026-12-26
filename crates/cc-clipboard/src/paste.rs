//! Pasting into the program that was in front before the panel.

use cc_shell::keys;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MENU, VK_RETURN, VK_RWIN, VK_SHIFT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, SetForegroundWindow};

/// Checks at 15 ms each. After this many, about two seconds, the entry just stays on the clipboard.
const PATIENCE: u32 = 130;
/// In front for this many checks in a row, so that it has set its own focus by then.
const STEADY: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Next {
    Wait,
    /// The keys are up: close the panel.
    Close,
    /// The program has the keyboard: press Ctrl+V.
    Press,
    GiveUp,
}

/// What a check found.
#[derive(Clone, Copy)]
pub struct Seen {
    /// Enter, a mouse button or a modifier is still down.
    pub held: bool,
    /// The program from before is in front.
    pub back: bool,
}

/// Decides when each step is safe. Holding Enter would otherwise type new lines into the other program, and
/// a held Shift would make Ctrl+V something else.
#[derive(Default)]
pub struct Waiting {
    checks: u32,
    steady: u32,
    closed: bool,
}

impl Waiting {
    pub fn check(&mut self, seen: Seen) -> Next {
        self.checks += 1;
        if self.checks > PATIENCE {
            return Next::GiveUp;
        }
        if !self.closed {
            self.closed = !seen.held;
            return if self.closed { Next::Close } else { Next::Wait };
        }
        self.steady = if seen.back && !seen.held { self.steady + 1 } else { 0 };
        if self.steady >= STEADY { Next::Press } else { Next::Wait }
    }
}

/// The window to paste into. As a number, because it may be gone by the time it is used.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Target(isize);

impl Target {
    /// What is in front now, before the panel opens.
    pub fn now() -> Target {
        Target(unsafe { GetForegroundWindow() }.0 as isize)
    }

    pub fn look(self) -> Seen {
        let keys = [VK_RETURN, VK_LBUTTON, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN];
        Seen { held: keys.into_iter().any(is_down), back: self.0 != 0 && self == Target::now() }
    }

    /// Works only while a window of ours is in front.
    pub fn bring_back(self) {
        if self.0 != 0 {
            let _ = unsafe { SetForegroundWindow(HWND(self.0 as _)) };
        }
    }
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

pub fn press() {
    keys::paste();
}

#[cfg(test)]
mod tests {
    use super::*;

    const UP: Seen = Seen { held: false, back: false };
    const HELD: Seen = Seen { held: true, back: false };
    const BACK: Seen = Seen { held: false, back: true };

    #[test]
    fn keys_come_up_before_the_panel_goes() {
        let mut w = Waiting::default();
        let steps = [HELD, HELD, UP, UP, BACK, BACK].map(|seen| w.check(seen));
        assert_eq!(steps, [Next::Wait, Next::Wait, Next::Close, Next::Wait, Next::Wait, Next::Press]);
    }

    #[test]
    fn nothing_is_pressed_in_another_program() {
        let mut w = Waiting::default();
        assert_eq!(w.check(UP), Next::Close);
        let mut last = Next::Wait;
        for i in 0..PATIENCE {
            // Now and then it flashes by, or a modifier is held.
            last = w.check(if i % 2 == 0 { BACK } else { Seen { held: true, back: true } });
            assert_ne!(last, Next::Press);
        }
        assert_eq!(last, Next::GiveUp);
    }
}
