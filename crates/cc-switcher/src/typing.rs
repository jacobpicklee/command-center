//! Which letter a key is. The panel never has the keyboard, so nobody else works it out.

use cc_shell::keys::Press;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardLayout, ToUnicodeEx, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};

/// Leaves an accent alone that somebody typed before in another program.
const CHANGE_NOTHING: u32 = 1 << 2;

/// With the keyboard layout of the program in front, as if Alt were not held. Capitals do not matter for a search.
pub fn letter(press: &Press) -> Option<char> {
    if press.ctrl {
        return None;
    }
    let mut keys = [0u8; 256];
    keys[VK_SHIFT.0 as usize] = if press.shift { 0x80 } else { 0 };
    let mut out = [0u16; 8];
    let length = unsafe {
        let layout = GetKeyboardLayout(GetWindowThreadProcessId(GetForegroundWindow(), None));
        ToUnicodeEx(press.vk.into(), press.scan.into(), &keys, &mut out, CHANGE_NOTHING, Some(layout))
    };
    let text = out.get(..usize::try_from(length).ok()?)?;
    char::decode_utf16(text.iter().copied()).next()?.ok().filter(|c| !c.is_control())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_that_are_the_same_everywhere() {
        let letter = |vk, scan, ctrl| letter(&Press { vk, scan, ctrl, ..Press::default() });
        assert_eq!(letter(0x20, 0x39, false), Some(' '));
        assert_eq!(letter(0x60, 0x52, false), Some('0'));
        assert_eq!(letter(0x20, 0x39, true), None);
        // F5, Home, Tab
        assert_eq!([(0x74, 0x3F), (0x24, 0x47), (0x09, 0x0F)].map(|(vk, scan)| letter(vk, scan, false)), [None; 3]);
    }
}
