//! Decides how to answer when Explorer shows the taskbar again. Occasional shows are normal and get
//! hidden at once. If something keeps showing it, we slow down, and then let it win.

/// Each show costs this much; time pays it back at the same rate.
const COST_MS: u64 = 3_000;
/// What a show costs while Explorer is still switching to auto-hide, which takes it several tries.
const COST_SETTLING_MS: u64 = 1_000;
/// About ten quick shows before slowing down, thirty while settling.
const LIMIT_MS: u64 = 30_000;
/// How long a disagreement may last before the taskbar goes back to normal for good.
const PATIENCE_MS: u64 = 30_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    HideNow,
    /// Leave it visible for this long, then hide it.
    HideAfter(u32),
    GiveUp,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Policy {
    debt: u64,
    last: u64,
    fighting_since: Option<u64>,
}

impl Policy {
    /// The taskbar was found visible at `now` (milliseconds on any steady clock). `settling` is for the first
    /// seconds after we asked for auto-hide.
    pub fn shown(&mut self, now: u64, settling: bool) -> Answer {
        let cost = if settling { COST_SETTLING_MS } else { COST_MS };
        self.debt = self.debt.saturating_sub(now.saturating_sub(self.last)) + cost;
        self.last = now;
        if self.debt > LIMIT_MS {
            self.fighting_since.get_or_insert(now);
        } else if self.debt <= LIMIT_MS / 2 {
            self.fighting_since = None;
        }
        match self.fighting_since {
            None => Answer::HideNow,
            Some(since) if now.saturating_sub(since) >= PATIENCE_MS => Answer::GiveUp,
            Some(_) => Answer::HideAfter(COST_MS as u32),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Something shows the taskbar `gap` ms after every hide. Returns (hides, time of giving up).
    fn fight(gap: u64, until: u64) -> (u32, Option<u64>) {
        let (mut policy, mut now, mut hides) = (Policy::default(), 1_000_000, 0);
        let start = now;
        while now - start < until {
            match policy.shown(now, false) {
                Answer::HideNow => {}
                Answer::HideAfter(ms) => now += ms as u64,
                Answer::GiveUp => return (hides, Some(now - start)),
            }
            hides += 1;
            now += gap;
        }
        (hides, None)
    }

    #[test]
    fn everyday_shows_are_hidden_at_once() {
        // One every 5 s for a day, as from a busy Win key.
        let mut policy = Policy::default();
        for i in 0..17_280 {
            assert_eq!(policy.shown(i * 5_000, false), Answer::HideNow);
        }
    }

    #[test]
    fn a_quick_burst_is_hidden_at_once() {
        let mut policy = Policy::default();
        assert!((0..10).all(|i| policy.shown(i * 50, false) == Answer::HideNow));
        assert!(
            (0..10).all(|i| policy.shown(60_000 + i * 50, false) == Answer::HideNow),
            "recovers after a calm minute"
        );
    }

    #[test]
    fn explorer_may_take_a_few_tries_to_settle() {
        let mut policy = Policy::default();
        assert!((0..25).all(|i| policy.shown(i * 100, true) == Answer::HideNow));
        assert!((0..100).any(|i| policy.shown(2_500 + i * 10, true) != Answer::HideNow), "but not for ever");
    }

    #[test]
    fn a_fight_is_bounded_and_ends() {
        for gap in [0, 1, 20, 100, 500, 1_000, 2_000] {
            let (hides, gave_up) = fight(gap, 600_000);
            assert!(gave_up.is_some(), "never gave up with gap {gap}");
            assert!(gave_up.unwrap() < 120_000, "gap {gap} took {gave_up:?}");
            assert!(hides < 50, "gap {gap} flickered {hides} times");
        }
    }

    #[test]
    fn clock_going_backwards_is_harmless() {
        let mut policy = Policy::default();
        assert_eq!(policy.shown(5_000, false), Answer::HideNow);
        assert_eq!(policy.shown(0, false), Answer::HideNow);
    }
}
