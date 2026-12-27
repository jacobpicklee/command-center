//! A Pokemon Emerald that plays by itself, for a widget. The game is a changed one: an autopilot inside presses the
//! buttons and writes what it is doing into the game's memory.
//!
//! The emulator is a library that a helper process loads, so that neither its memory nor a crash of it is ours. The helper
//! sends pictures and a [`Status`]. [`Player`] is our side of it, and `helper` the other.

mod engine;
pub mod helper;
mod player;
mod saves;
mod status;

pub use player::{Frame, Player};
pub use status::{Doing, Status};

use std::path::Path;

/// The first argument of the helper process. Its program has to call [`helper::run`] then.
pub const HELPER: &str = "--emerald";

/// The size of a picture.
pub const WIDTH: u32 = 240;
pub const HEIGHT: u32 = 160;

const LIBRARY: &str = "emerald.dll";
const GAME: &str = "emerald.gba";
/// The game to begin with, if nothing was played yet.
const FIRST_SAVE: &str = "emerald.sav";

/// Whether the emulator and the game are in this folder. Neither comes with the program.
pub fn is_in(files: &Path) -> bool {
    files.join(LIBRARY).is_file() && files.join(GAME).is_file()
}

// To the helper: how many Ultra Balls were earned so far, two bytes each time that changes.
// From the helper: one of these bytes, and what belongs to it.
/// A status, zeros without one, then an [`Area`] and its part of the picture, line by line.
const FRAME: u8 = 1;
/// Why it ends: a length and that much text.
const FAILED: u8 = 2;

const PICTURE: usize = (WIDTH * HEIGHT * 4) as usize;
const LINE: usize = WIDTH as usize * 4;

/// A part of a picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub x: u8,
    pub y: u8,
    /// Zero, like the height, if there is nothing.
    pub w: u8,
    pub h: u8,
}

impl Area {
    /// The smallest with everything that is not the same in both.
    fn between(before: &[u8], now: &[u8]) -> Area {
        let mut all: Option<[usize; 4]> = None;
        let lines = before.as_chunks::<LINE>().0.iter().zip(now.as_chunks::<LINE>().0);
        for (y, (before, now)) in lines.enumerate() {
            if before == now {
                continue;
            }
            let mut other = before.as_chunks::<4>().0.iter().zip(now.as_chunks::<4>().0).map(|(a, b)| a != b);
            let (Some(first), last) = (other.position(|o| o), other.rposition(|o| o)) else { continue };
            // The second search began behind the first find.
            let last = last.map_or(first, |last| first + 1 + last);
            let [left, top, right, _] = all.unwrap_or([first, y, last, y]);
            all = Some([left.min(first), top, right.max(last), y]);
        }
        let Some([left, top, right, bottom]) = all else { return Area::default() };
        Area { x: left as u8, y: top as u8, w: (right - left + 1) as u8, h: (bottom - top + 1) as u8 }
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// The smallest with both.
    fn with(self, other: Area) -> Area {
        if self.is_empty() || other.is_empty() {
            return if self.is_empty() { other } else { self };
        }
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let right = (self.x + self.w).max(other.x + other.w);
        let bottom = (self.y + self.h).max(other.y + other.h);
        Area { x, y, w: right - x, h: bottom - y }
    }

    /// `None` if it is not inside of a picture.
    fn parse(from: [u8; 4]) -> Option<Area> {
        let [x, y, w, h] = from;
        let fits = u32::from(x) + u32::from(w) <= WIDTH && u32::from(y) + u32::from(h) <= HEIGHT;
        fits.then_some(Area { x, y, w, h })
    }

    fn bytes(&self) -> [u8; 4] {
        [self.x, self.y, self.w, self.h]
    }

    /// Where its lines are in the bytes of a picture.
    fn lines(self) -> impl Iterator<Item = std::ops::Range<usize>> {
        let (start, length) = (self.y as usize * LINE + self.x as usize * 4, self.w as usize * 4);
        (0..self.h as usize).map(move |y| start + y * LINE..start + y * LINE + length)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_what_changed() {
        let before = vec![0; PICTURE];
        assert!(Area::between(&before, &before).is_empty());
        let with = |points: &[(usize, usize)]| {
            let mut now = before.clone();
            points.iter().for_each(|(x, y)| now[y * LINE + x * 4 + 2] = 9);
            Area::between(&before, &now)
        };
        assert_eq!(with(&[(7, 3)]), Area { x: 7, y: 3, w: 1, h: 1 });
        assert_eq!(with(&[(7, 3), (9, 3)]), Area { x: 7, y: 3, w: 3, h: 1 });
        assert_eq!(with(&[(100, 3), (20, 50), (30, 50)]), Area { x: 20, y: 3, w: 81, h: 48 });
        assert_eq!(with(&[(0, 0), (239, 159)]), Area { x: 0, y: 0, w: 240, h: 160 });
        assert_eq!(Area::between(&before, &vec![1; PICTURE]), Area { x: 0, y: 0, w: 240, h: 160 });
    }

    #[test]
    fn adds_areas() {
        let (a, b) = (Area { x: 10, y: 20, w: 5, h: 5 }, Area { x: 200, y: 0, w: 40, h: 160 });
        assert_eq!(a.with(b), Area { x: 10, y: 0, w: 230, h: 160 });
        assert_eq!((a.with(Area::default()), Area::default().with(a)), (a, a));
        assert_eq!(a.with(a), a);
    }

    #[test]
    fn refuses_areas_outside() {
        assert!(Area::parse([0, 0, 240, 160]).is_some());
        assert_eq!(Area::parse([1, 0, 240, 160]), None);
        assert_eq!(Area::parse([0, 255, 1, 255]), None);
    }
}
