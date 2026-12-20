//! How fast a download is, and how long it still takes.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// What the speed is averaged over.
const OVER: Duration = Duration::from_secs(5);
/// Less than this says nothing yet.
const ENOUGH: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Default)]
pub struct Rate {
    /// When how many bytes were here. Never more than `OVER` covers, and that is little: progress comes a few times
    /// a second.
    seen: VecDeque<(Instant, u64)>,
}

impl Rate {
    pub fn add(&mut self, now: Instant, bytes: u64) {
        // A file that arrived broken is fetched again, and the count goes back.
        if self.seen.back().is_some_and(|&(_, b)| b > bytes) {
            self.seen.clear();
        }
        self.seen.push_back((now, bytes));
        // One older entry stays, so there is always something to compare with.
        while self.seen.get(1).is_some_and(|&(at, _)| now - at >= OVER) {
            self.seen.pop_front();
        }
    }

    /// Bytes per second.
    pub fn speed(&self) -> Option<u64> {
        let (&(from, first), &(to, last)) = (self.seen.front()?, self.seen.back()?);
        let time = to - from;
        (time >= ENOUGH).then(|| ((last - first) as f64 / time.as_secs_f64()) as u64)
    }

    /// Until `of` bytes are here.
    pub fn remaining(&self, of: u64) -> Option<Duration> {
        let speed = self.speed().filter(|s| *s > 0)?;
        let left = of.saturating_sub(self.seen.back()?.1);
        Some(Duration::from_secs(left.div_ceil(speed)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MB: u64 = 1 << 20;

    fn run(rate: &mut Rate, start: Instant, steps: impl IntoIterator<Item = (u64, u64)>) {
        for (ms, bytes) in steps {
            rate.add(start + Duration::from_millis(ms), bytes);
        }
    }

    #[test]
    fn steady() {
        let mut r = Rate::default();
        let start = Instant::now();
        assert_eq!((r.speed(), r.remaining(MB)), (None, None));
        run(&mut r, start, [(0, 0), (500, 5 * MB)]);
        assert_eq!(r.speed(), None, "too early to tell");
        run(&mut r, start, [(1000, 10 * MB)]);
        assert_eq!(r.speed(), Some(10 * MB));
        assert_eq!(r.remaining(100 * MB), Some(Duration::from_secs(9)));
        assert_eq!(r.remaining(5 * MB), Some(Duration::ZERO), "never negative");
    }

    #[test]
    fn only_the_last_seconds_count() {
        let mut r = Rate::default();
        let start = Instant::now();
        run(&mut r, start, (0..50).map(|i| (i * 200, i * 10 * MB)));
        let fast = r.speed().unwrap();
        assert!((49 * MB..=51 * MB).contains(&fast), "{fast}");
        let before = 490 * MB;
        run(&mut r, start, (50..90).map(|i| (i * 200, before + (i - 49) * MB)));
        let slow = r.speed().unwrap();
        assert!((4 * MB..=6 * MB).contains(&slow), "{slow}");
        assert!(r.seen.len() < 40, "bounded: {}", r.seen.len());
    }

    #[test]
    fn going_back_and_standing_still() {
        let mut r = Rate::default();
        let start = Instant::now();
        run(&mut r, start, [(0, 0), (2000, 20 * MB), (2200, 12 * MB)]);
        assert_eq!(r.speed(), None, "starts over");
        run(&mut r, start, [(4200, 12 * MB)]);
        assert_eq!((r.speed(), r.remaining(20 * MB)), (Some(0), None));
    }
}
