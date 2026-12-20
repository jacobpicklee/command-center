//! Where a game's window goes, and for how long it is kept there.

use cc_core::PxRect;
use std::time::{Duration, Instant};

/// Places at the corners. Whoever comes after that is centred.
pub const CORNERS: usize = 4;

/// A window that takes longer than this to appear is left where it is.
const PATIENCE: Duration = Duration::from_secs(120);
/// A game moves its own window while it starts. After this, it stays where it or the user puts it.
const SETTLING: Duration = Duration::from_secs(15);
/// Between two attempts, so a game that insists on another size cannot keep us busy.
const APART: Duration = Duration::from_millis(250);
/// Windows rounds when a program is scaled.
const CLOSE_ENOUGH: i32 = 2;

/// The first corner that is not in `taken`, or [`CORNERS`] for the middle.
pub fn free(taken: &[usize]) -> usize {
    (0..CORNERS).find(|spot| !taken.contains(spot)).unwrap_or(CORNERS)
}

/// A quarter of `work`: top left, top right, bottom left, bottom right. Anything above that is as large, in the
/// middle.
pub fn spot(work: PxRect, spot: usize) -> PxRect {
    let (w, h) = (work.w / 2, work.h / 2);
    match spot {
        0 => PxRect::new(work.x, work.y, w, h),
        1 => PxRect::new(work.x + w, work.y, w, h),
        2 => PxRect::new(work.x, work.y + h, w, h),
        3 => PxRect::new(work.x + w, work.y + h, w, h),
        _ => PxRect::new(work.x + (work.w - w) / 2, work.y + (work.h - h) / 2, w, h),
    }
}

/// What to do with a window that is not where it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Place,
    /// Look at it again after this long.
    Later(Duration),
    Nothing,
}

/// Decides when to put one starting game's window back in its place.
#[derive(Debug)]
pub struct Settle {
    pub target: PxRect,
    started: Instant,
    appeared: Option<Instant>,
    placed: Option<Instant>,
}

impl Settle {
    pub fn new(target: PxRect, now: Instant) -> Settle {
        Settle { target, started: now, appeared: None, placed: None }
    }

    /// The window is at `at` now.
    pub fn seen(&mut self, at: PxRect, now: Instant) -> Do {
        self.appeared.get_or_insert(now);
        if self.is_over(now) || near(at, self.target) {
            return Do::Nothing;
        }
        if let Some(wait) = self.placed.and_then(|p| APART.checked_sub(now - p)).filter(|w| !w.is_zero()) {
            return Do::Later(wait);
        }
        self.placed = Some(now);
        Do::Place
    }

    pub fn ends(&self) -> Instant {
        self.appeared.map_or(self.started + PATIENCE, |a| a + SETTLING)
    }

    pub fn is_over(&self, now: Instant) -> bool {
        now >= self.ends()
    }
}

fn near(a: PxRect, b: PxRect) -> bool {
    [(a.x, b.x), (a.y, b.y), (a.w, b.w), (a.h, b.h)].iter().all(|(a, b)| (a - b).abs() <= CLOSE_ENOUGH)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORK: PxRect = PxRect::new(0, 40, 2560, 1400);

    #[test]
    fn corners_then_the_middle() {
        assert_eq!(spot(WORK, 0), PxRect::new(0, 40, 1280, 700));
        assert_eq!(spot(WORK, 1), PxRect::new(1280, 40, 1280, 700));
        assert_eq!(spot(WORK, 2), PxRect::new(0, 740, 1280, 700));
        assert_eq!(spot(WORK, 3), PxRect::new(1280, 740, 1280, 700));
        assert_eq!(spot(WORK, 4), PxRect::new(640, 390, 1280, 700));
        assert_eq!(spot(WORK, 9), spot(WORK, 4));
    }

    #[test]
    fn the_first_free_corner() {
        assert_eq!(free(&[]), 0);
        assert_eq!(free(&[0, 1]), 2);
        assert_eq!(free(&[1, 3, 0]), 2);
        assert_eq!(free(&[1]), 0, "whoever had it has ended");
        assert_eq!(free(&[0, 1, 2, 3]), CORNERS);
        assert_eq!(free(&[0, 1, 2, 3, 4]), CORNERS, "several share the middle");
    }

    #[test]
    fn a_game_that_moves_itself_is_put_back_for_a_while() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let target = spot(WORK, 0);
        let own = PxRect::new(300, 300, 800, 600);
        let mut s = Settle::new(target, start);
        assert!(!s.is_over(at(60_000)), "loading may take a while");
        assert_eq!(s.seen(own, at(60_000)), Do::Place);
        assert_eq!(s.seen(target, at(60_010)), Do::Nothing);
        assert_eq!(s.seen(PxRect { w: target.w + 1, ..target }, at(60_020)), Do::Nothing, "a rounding error");
        assert_eq!(s.seen(own, at(60_100)), Do::Later(Duration::from_millis(150)));
        assert_eq!(s.seen(own, at(60_250)), Do::Place);
        assert_eq!(s.seen(own, at(74_900)), Do::Place);
        assert!(s.is_over(at(75_000)));
        assert_eq!(s.seen(own, at(75_000)), Do::Nothing);
    }

    #[test]
    fn a_window_that_never_comes() {
        let now = Instant::now();
        let s = Settle::new(WORK, now);
        assert_eq!(s.ends(), now + PATIENCE);
        assert!(s.is_over(now + PATIENCE));
    }
}
