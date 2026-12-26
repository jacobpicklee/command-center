use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
};

/// A global shortcut, written like `Ctrl+Tab` in the config file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    pub vk: u16,
}

const NAMED: &[(&str, u16)] = &[
    ("`", 0xC0),
    ("Tab", 0x09),
    ("Space", 0x20),
    ("Enter", 0x0D),
    ("Esc", 0x1B),
    ("Backspace", 0x08),
    ("PrtSc", 0x2C),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
    ("Home", 0x24),
    ("End", 0x23),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("-", 0xBD),
    ("=", 0xBB),
    ("[", 0xDB),
    ("]", 0xDD),
    ("\\", 0xDC),
    (";", 0xBA),
    ("'", 0xDE),
    (",", 0xBC),
    (".", 0xBE),
    ("/", 0xBF),
];

fn key_name(vk: u16) -> Option<String> {
    if let Some((name, _)) = NAMED.iter().find(|(_, v)| *v == vk) {
        return Some(name.to_string());
    }
    match vk {
        0x30..=0x39 | 0x41..=0x5A => Some(char::from(vk as u8).to_string()),
        0x70..=0x87 => Some(format!("F{}", vk - 0x6F)),
        _ => None,
    }
}

impl Hotkey {
    /// From a key press in the overlay. `None` for a bare key or a modifier on its own.
    pub fn from_press(vk: u16, ctrl: bool, shift: bool, alt: bool) -> Option<Hotkey> {
        key_name(vk)?;
        let function_key = (0x70..=0x87).contains(&vk);
        (ctrl || alt || function_key).then_some(Hotkey { ctrl, alt, shift, win: false, vk })
    }

    pub(crate) fn modifiers(&self) -> HOT_KEY_MODIFIERS {
        let mut m = MOD_NOREPEAT;
        for (on, flag) in [(self.ctrl, MOD_CONTROL), (self.alt, MOD_ALT), (self.shift, MOD_SHIFT), (self.win, MOD_WIN)]
        {
            if on {
                m |= flag;
            }
        }
        m
    }
}

impl fmt::Display for Hotkey {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        for (on, name) in [(self.win, "Win+"), (self.ctrl, "Ctrl+"), (self.alt, "Alt+"), (self.shift, "Shift+")] {
            if on {
                f.write_str(name)?;
            }
        }
        f.write_str(&key_name(self.vk).unwrap_or_default())
    }
}

impl FromStr for Hotkey {
    type Err = String;

    fn from_str(s: &str) -> Result<Hotkey, String> {
        let mut key = Hotkey { ctrl: false, alt: false, shift: false, win: false, vk: 0 };
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => key.ctrl = true,
                "alt" => key.alt = true,
                "shift" => key.shift = true,
                "win" => key.win = true,
                name => {
                    key.vk = (1..=0xFFu16)
                        .find(|&vk| key_name(vk).is_some_and(|n| n.eq_ignore_ascii_case(name)))
                        .ok_or_else(|| format!("unknown key `{part}` in `{s}`"))?;
                }
            }
        }
        if key.vk == 0 { Err(format!("no key in `{s}`")) } else { Ok(key) }
    }
}

impl Serialize for Hotkey {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for Hotkey {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Hotkey, D::Error> {
        String::deserialize(d)?.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        for s in ["Ctrl+`", "Ctrl+Tab", "Alt+Shift+F12", "Win+Ctrl+A", "Ctrl+7", "PrtSc", "Alt+PrtSc"] {
            assert_eq!(s.parse::<Hotkey>().unwrap().to_string(), s);
        }
        assert!("Ctrl+".parse::<Hotkey>().is_err());
        assert!("Ctrl+Nope".parse::<Hotkey>().is_err());
    }

    #[test]
    fn bare_letters_are_refused() {
        assert!(Hotkey::from_press(0x41, false, true, false).is_none());
        assert!(Hotkey::from_press(0x41, true, false, false).is_some());
        assert!(Hotkey::from_press(0x11, true, false, false).is_none(), "Ctrl alone");
    }
}
