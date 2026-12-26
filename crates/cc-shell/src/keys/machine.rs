//! What to do with each key event, as a pure function.
//!
//! The rules that keep the Win key from sticking: a Win key event is never swallowed, so Windows always
//! knows the real state. A key release is swallowed only if its press was.

use super::Combo;
use super::switching::{Switch, Switching};

const LWIN: u32 = 0x5B;
const RWIN: u32 = 0x5C;

/// A swallowed key that has not repeated for this long was released where we could not see it, for
/// example on the lock screen. The slowest keyboard repeat setting starts after one second.
const REPEAT_MS: u32 = 2_500;

/// What Windows says was held just before this event. We never keep our own idea of it, because events
/// go missing while the lock screen or an admin window has the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Held {
    pub win: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub shift: bool,
    /// The key of this event, so a press is a repeat.
    pub same: bool,
}

impl Held {
    fn other(&self) -> bool {
        self.alt || self.ctrl || self.shift
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Event {
    pub vk: u32,
    pub scan: u32,
    pub down: bool,
    pub time: u32,
    pub held: Held,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    /// The Win key that went down with nothing since.
    tap: Option<u32>,
    /// When A, N, V and the volume keys were last swallowed, while they are held.
    eaten: [Option<u32>; 6],
    pub switching: Switching,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Action {
    /// Report this combo. If Win is held, send a harmless key first, so that Windows does not see a lone Win press.
    pub fire: Option<Combo>,
    /// Report this about Alt+Tab.
    pub switch: Option<Switch>,
    /// Send the harmless key for that too.
    pub mask: bool,
    /// Keep this event from Windows.
    pub swallow: bool,
}

/// The claimed combos as bits.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Claimed(pub u8);

impl Claimed {
    /// Alt+Tab, next to the bits of the combos.
    pub const SWITCHING: Claimed = Claimed(1 << 7);

    pub fn of(combos: &[Combo]) -> Claimed {
        Claimed(combos.iter().fold(0, |bits, c| bits | 1 << *c as u8))
    }

    pub fn has(self, combo: Combo) -> bool {
        self.0 & 1 << combo as u8 != 0
    }

    fn has_switching(self) -> bool {
        self.0 & Claimed::SWITCHING.0 != 0
    }
}

impl State {
    pub const fn new() -> State {
        State { tap: None, eaten: [None; 6], switching: Switching::new() }
    }

    /// A Win tap may be under way, so mouse buttons matter.
    pub fn tap_pending(&self) -> bool {
        self.tap.is_some()
    }

    /// A click means something right now.
    pub fn wants_mouse(&self) -> bool {
        self.tap_pending() || self.switching.session().is_some()
    }

    /// A mouse button or wheel was used: Win is now a modifier, as in Win+drag.
    pub fn mouse(&mut self) {
        self.tap = None;
    }

    pub fn key(&mut self, e: &Event, claimed: Claimed) -> Action {
        if let Some(answer) = self.switching.key(e, claimed.has_switching()) {
            self.tap = None;
            // The A of a Win+A may be let go only now.
            let combo = if e.down { Action::default() } else { self.letter(e, Claimed::default()) };
            let swallow = answer.swallow || combo.swallow;
            return Action { switch: answer.report, mask: answer.mask, swallow, fire: None };
        }
        if matches!(e.vk, LWIN | RWIN) { self.win(e, claimed) } else { self.letter(e, claimed) }
    }

    fn win(&mut self, e: &Event, claimed: Claimed) -> Action {
        if e.down {
            // A repeat changes nothing, in particular it does not turn Win+E back into a tap.
            if !e.held.same {
                let alone = !e.held.win && !e.held.other() && claimed.has(Combo::WinTap);
                self.tap = alone.then_some(e.vk);
            }
            return Action::default();
        }
        let tapped = self.tap.take() == Some(e.vk) && claimed.has(Combo::WinTap);
        Action { fire: tapped.then_some(Combo::WinTap), ..Action::default() }
    }

    fn letter(&mut self, e: &Event, claimed: Claimed) -> Action {
        self.tap = None;
        let (combo, eaten) = match e.vk {
            0x41 => (Combo::WinA, &mut self.eaten[0]),
            0x4E => (Combo::WinN, &mut self.eaten[1]),
            0x56 => (Combo::WinV, &mut self.eaten[2]),
            0xAD => (Combo::Mute, &mut self.eaten[3]),
            0xAE => (Combo::VolumeDown, &mut self.eaten[4]),
            0xAF => (Combo::VolumeUp, &mut self.eaten[5]),
            _ => return Action::default(),
        };
        let was_eaten = eaten.take();
        if !e.down {
            return Action { swallow: was_eaten.is_some(), ..Action::default() };
        }
        if was_eaten.is_some_and(|t| e.time.wrapping_sub(t) < REPEAT_MS) {
            *eaten = Some(e.time);
            let again = matches!(combo, Combo::VolumeDown | Combo::VolumeUp) && claimed.has(combo);
            return Action { fire: again.then_some(combo), swallow: true, ..Action::default() };
        }
        let volume = matches!(combo, Combo::Mute | Combo::VolumeDown | Combo::VolumeUp);
        if claimed.has(combo) && !e.held.same && (volume || e.held.win && !e.held.other()) {
            *eaten = Some(e.time);
            return Action { fire: Some(combo), swallow: true, ..Action::default() };
        }
        Action::default()
    }
}

#[cfg(test)]
mod tests;
