//! Synthetic keys. All carry our mark, so our own hook lets them through.

use super::Combo;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, SendInput,
    VIRTUAL_KEY, VK_A, VK_CONTROL, VK_LWIN, VK_N, VK_RWIN, VK_V, VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};

pub const MARK: usize = 0x6363_4B59;

/// Not assigned to any key. Windows still counts it as "something was pressed with it".
const HARMLESS: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

type Key = (VIRTUAL_KEY, bool);

const PASTE: &[Key] = &[(VK_CONTROL, true), (VK_V, true), (VK_V, false), (VK_CONTROL, false)];

/// Keeps Windows from seeing the held modifier as pressed on its own, which would open Start or a menu when it is
/// released. Returns whether it worked.
pub fn mask() -> bool {
    send(&[(HARMLESS, true), (HARMLESS, false)])
}

pub fn native(combo: Combo) {
    send_or_let_go(native_keys(combo, held(VK_LWIN) || held(VK_RWIN)));
}

pub fn paste() {
    send_or_let_go(PASTE);
}

fn send_or_let_go(keys: &[Key]) {
    if !send(keys) {
        // Part of it may have gone through. Releasing a key that is up does nothing.
        for &(key, _) in keys.iter().rev() {
            send(&[(key, false)]);
        }
    }
}

/// With Win already under the user's finger, pressing it again would release it behind their back.
fn native_keys(combo: Combo, win_held: bool) -> &'static [Key] {
    const A: &[Key] = &[(VK_LWIN, true), (VK_A, true), (VK_A, false), (VK_LWIN, false)];
    const N: &[Key] = &[(VK_LWIN, true), (VK_N, true), (VK_N, false), (VK_LWIN, false)];
    const V: &[Key] = &[(VK_LWIN, true), (VK_V, true), (VK_V, false), (VK_LWIN, false)];
    match combo {
        Combo::Mute => &[(VK_VOLUME_MUTE, true), (VK_VOLUME_MUTE, false)],
        Combo::VolumeDown => &[(VK_VOLUME_DOWN, true), (VK_VOLUME_DOWN, false)],
        Combo::VolumeUp => &[(VK_VOLUME_UP, true), (VK_VOLUME_UP, false)],
        Combo::WinTap => &[(VK_LWIN, true), (VK_LWIN, false)],
        Combo::WinA if win_held => &A[1..3],
        Combo::WinN if win_held => &N[1..3],
        Combo::WinV if win_held => &V[1..3],
        Combo::WinA => A,
        Combo::WinN => N,
        Combo::WinV => V,
    }
}

pub fn held(key: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
}

/// All or nothing as far as the caller is concerned. No allocation: the hook calls this.
fn send(keys: &[Key]) -> bool {
    let mut inputs = [INPUT::default(); 4];
    for (input, &(key, down)) in inputs.iter_mut().zip(keys) {
        *input = keyboard(key, down);
    }
    let inputs = &inputs[..keys.len().min(4)];
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) as usize == keys.len() }
}

fn keyboard(key: VIRTUAL_KEY, down: bool) -> INPUT {
    let mut flags = if down { Default::default() } else { KEYEVENTF_KEYUP };
    if matches!(key, VK_LWIN | VK_RWIN | VK_VOLUME_MUTE | VK_VOLUME_DOWN | VK_VOLUME_UP) {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let ki = KEYBDINPUT { wVk: key, dwFlags: flags, dwExtraInfo: MARK, ..Default::default() };
    INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_combos_release_what_they_press() {
        for combo in Combo::ALL {
            for win_held in [false, true] {
                let keys = native_keys(combo, win_held);
                assert!(keys.len() <= 4);
                let mut down = Vec::new();
                for &(key, press) in keys {
                    if press { down.push(key) } else { assert_eq!(down.pop(), Some(key)) }
                }
                assert!(down.is_empty());
            }
        }
        assert!(native_keys(Combo::WinA, true).iter().all(|k| k.0 != VK_LWIN), "the held Win key is left alone");
    }
}
