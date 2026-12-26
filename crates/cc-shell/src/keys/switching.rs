//! Alt+Tab as a pure function: a session that lasts from the Tab press until Alt goes up.
//!
//! The rules that keep keys from sticking: modifiers are never swallowed, so Windows always knows the real state.
//! Any other key release is swallowed only if its press was, and never while Windows believes the key is down.

use super::machine::Event;

const TAB: u32 = 0x09;
const ESCAPE: u32 = 0x1B;

/// A swallowed key that has not repeated for this long was released where we could not see it.
const REPEAT_MS: u32 = 2_500;

/// What happens in a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// Alt+Tab, or with `back` Alt+Shift+Tab.
    Begin { back: bool },
    /// Any other key while Alt is held.
    Key(Press),
    /// Alt went up: switch now.
    Commit,
    /// Esc, a click elsewhere, or Alt went up where we could not see it.
    Cancel,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Press {
    pub vk: u16,
    pub scan: u16,
    pub shift: bool,
    pub ctrl: bool,
    /// The key is being held.
    pub repeat: bool,
}

/// One bit for each virtual key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Keys([u64; 4]);

impl Keys {
    const fn none() -> Keys {
        Keys([0; 4])
    }
    fn at(vk: u32) -> (usize, u64) {
        ((vk as usize >> 6) & 3, 1 << (vk & 63))
    }
    fn has(&self, vk: u32) -> bool {
        let (word, bit) = Keys::at(vk);
        self.0[word] & bit != 0
    }
    fn add(&mut self, vk: u32) {
        let (word, bit) = Keys::at(vk);
        self.0[word] |= bit;
    }
    /// Whether it was there.
    fn take(&mut self, vk: u32) -> bool {
        let had = self.has(vk);
        let (word, bit) = Keys::at(vk);
        self.0[word] &= !bit;
        had
    }
}

/// What to do with a key that belongs to us.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    pub report: Option<Switch>,
    pub swallow: bool,
    /// Send a harmless key first. Windows would otherwise see Alt, or Alt+Shift, on its own, which opens menus and
    /// changes the keyboard layout.
    pub mask: bool,
}

const PASS: Answer = Answer { report: None, swallow: false, mask: false };
const SWALLOW: Answer = Answer { swallow: true, ..PASS };

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Switching {
    on: bool,
    /// Counts sessions, so that a late answer to an old one does nothing to the next.
    number: u32,
    /// This press of Alt belongs to Windows, which has its own Alt+Tab open.
    stock: bool,
    /// Keys that are down and whose press was swallowed.
    eaten: Keys,
    /// When a press was last swallowed.
    last: u32,
}

impl Switching {
    pub const fn new() -> Switching {
        Switching { on: false, number: 0, stock: false, eaten: Keys::none(), last: 0 }
    }

    /// The running session.
    pub fn session(&self) -> Option<u32> {
        self.on.then_some(self.number)
    }

    pub fn number(&self) -> u32 {
        self.number
    }

    /// Keys go to Windows again, except for those that are still held.
    pub fn end(&mut self) {
        self.on = false;
    }

    #[cfg(test)]
    pub fn holds_nothing(&self) -> bool {
        !self.on && self.eaten == Keys::none()
    }

    /// `None` if the key is none of our business. With `claimed` false, nobody wants Alt+Tab.
    pub fn key(&mut self, e: &Event, claimed: bool) -> Option<Answer> {
        if !e.held.alt {
            self.stock = false;
        }
        if self.on && (!claimed || !e.held.alt) {
            // Alt went up on the lock screen or in an admin window. This key is meant for whatever is in front.
            self.on = false;
            let rest = self.idle(e, claimed).unwrap_or(PASS);
            return Some(Answer { report: rest.report.or(Some(Switch::Cancel)), ..rest });
        }
        if self.on { self.during(e) } else { self.idle(e, claimed) }
    }

    fn idle(&mut self, e: &Event, claimed: bool) -> Option<Answer> {
        if !e.down {
            return self.release(e);
        }
        if self.eaten.has(e.vk) {
            if self.recent(e) {
                self.last = e.time;
                return Some(SWALLOW);
            }
            self.eaten.take(e.vk);
        }
        if e.vk != TAB || !e.held.alt {
            return None;
        }
        // Ctrl+Alt+Tab is another thing, and AltGr is Ctrl+Alt.
        if !claimed || self.stock || e.held.win || e.held.ctrl || e.held.same {
            self.stock = true;
            return None;
        }
        self.on = true;
        self.number = self.number.wrapping_add(1);
        self.eat(e);
        Some(Answer { report: Some(Switch::Begin { back: e.held.shift }), swallow: true, mask: true })
    }

    fn during(&mut self, e: &Event) -> Option<Answer> {
        match e.vk {
            // Alt
            0x12 | 0xA4 | 0xA5 => {
                if e.down {
                    return Some(PASS);
                }
                self.on = false;
                return Some(Answer { report: Some(Switch::Commit), ..PASS });
            }
            // Win
            0x5B | 0x5C => {
                self.on = false;
                return Some(Answer { report: Some(Switch::Cancel), ..PASS });
            }
            // Shift, Ctrl and the locks.
            0x10 | 0x11 | 0x14 | 0x90 | 0x91 | 0xA0..=0xA3 => return Some(PASS),
            // PrtSc, media and volume keys, and those that programs send for reasons of their own.
            0x2C | 0xA6..=0xB7 | 0xE7 | 0xE8 | 0xFF => return None,
            _ => {}
        }
        if !e.down {
            return self.release(e);
        }
        if e.held.same {
            // Down since before the session, so Windows gets its release too.
            return Some(SWALLOW);
        }
        let repeat = self.eaten.has(e.vk) && self.recent(e);
        self.eat(e);
        let report = if e.vk == ESCAPE {
            self.on = false;
            Switch::Cancel
        } else {
            let (shift, ctrl) = (e.held.shift, e.held.ctrl);
            Switch::Key(Press { vk: e.vk as u16, scan: e.scan as u16, shift, ctrl, repeat })
        };
        Some(Answer { report: Some(report), swallow: true, mask: e.held.shift })
    }

    fn release(&mut self, e: &Event) -> Option<Answer> {
        (self.eaten.take(e.vk) && !e.held.same).then_some(SWALLOW)
    }

    fn eat(&mut self, e: &Event) {
        self.eaten.add(e.vk);
        self.last = e.time;
    }

    fn recent(&self, e: &Event) -> bool {
        e.time.wrapping_sub(self.last) < REPEAT_MS
    }
}
