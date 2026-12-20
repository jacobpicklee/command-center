//! Telling how far a job is, not more often than anybody can read, and sharing the job between threads.

use crate::{Error, Progress, Result};
use cc_base::Callback;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const PAUSE: Duration = Duration::from_millis(200);

pub struct Reporter<'a> {
    to: &'a Callback<Progress>,
    last: Mutex<Option<Instant>>,
}

impl<'a> Reporter<'a> {
    pub fn new(to: &'a Callback<Progress>) -> Reporter<'a> {
        Reporter { to, last: Mutex::new(None) }
    }

    /// `now` is not called if the last report was a moment ago.
    pub fn tell(&self, now: impl FnOnce() -> Progress) {
        // Another thread is telling something right now.
        let Ok(mut last) = self.last.try_lock() else { return };
        if last.is_none_or(|last| last.elapsed() >= PAUSE) {
            *last = Some(Instant::now());
            // Under the lock, so that reports arrive in order.
            (self.to)(now());
        }
    }

    /// For the end of a phase.
    pub fn tell_always(&self, now: Progress) {
        let mut last = self.last.lock().unwrap_or_else(|e| e.into_inner());
        *last = Some(Instant::now());
        (self.to)(now);
    }
}

/// Tells a piece of work when to give up: the user stopped it, or another piece failed.
pub struct Halt<'a> {
    stop: &'a AtomicBool,
    failed: AtomicBool,
}

impl<'a> Halt<'a> {
    pub fn new(stop: &'a AtomicBool) -> Halt<'a> {
        Halt { stop, failed: AtomicBool::new(false) }
    }

    pub fn is_set(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.failed.load(Ordering::Relaxed)
    }
}

/// Works on `items` with up to `threads` threads, the first items first. Each thread keeps one `S`. Returns when all of
/// them are done, with the first error.
pub fn for_each<'t, T: Sync, S>(
    threads: usize,
    items: &'t [T],
    stop: &AtomicBool,
    start: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, &'t T, &Halt) -> Result<()> + Sync,
) -> Result<()> {
    let halt = Halt::new(stop);
    let next = AtomicUsize::new(0);
    let first_error = Mutex::new(None);
    let run = || {
        let mut state = None;
        while !halt.is_set() {
            let Some(item) = items.get(next.fetch_add(1, Ordering::Relaxed)) else { break };
            if let Err(e) = work(state.get_or_insert_with(&start), item, &halt) {
                first_error.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                halt.failed.store(true, Ordering::Relaxed);
            }
        }
    };
    std::thread::scope(|scope| {
        for _ in 1..threads.min(items.len()) {
            // With fewer threads it only takes longer.
            let _ = std::thread::Builder::new().name("cc-play".into()).spawn_scoped(scope, run);
        }
        run();
    });
    if stop.load(Ordering::Relaxed) {
        return Err(Error::Stopped);
    }
    first_error.into_inner().unwrap_or_else(|e| e.into_inner()).map_or(Ok(()), Err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::failed;
    use crate::testing::listen;

    #[test]
    fn reports_come_rarely_but_the_last_one_always() {
        let (callback, heard) = listen();
        let reporter = Reporter::new(&callback);
        let at = |done| Progress::Checking { done, of: 9 };
        for done in 0..9 {
            reporter.tell(|| at(done));
        }
        reporter.tell_always(at(9));
        assert_eq!(*heard.lock().unwrap(), [at(0), at(9)]);
    }

    #[test]
    fn everything_is_worked_on_once() {
        let items: Vec<usize> = (1..=100).collect();
        let sum = AtomicUsize::new(0);
        let add = |_: &mut (), n: &usize, _: &Halt| {
            sum.fetch_add(*n, Ordering::Relaxed);
            Ok(())
        };
        for_each(8, &items, &AtomicBool::new(false), || (), add).unwrap();
        assert_eq!(sum.load(Ordering::Relaxed), 5050);
        for_each(8, &[], &AtomicBool::new(false), || (), add).unwrap();
    }

    #[test]
    fn the_first_error_stops_the_others() {
        let result = for_each(
            4,
            &[1, 2, 3, 4],
            &AtomicBool::new(false),
            || (),
            |_, n, halt| {
                if *n == 1 {
                    return failed("one");
                }
                while !halt.is_set() {
                    std::thread::yield_now();
                }
                Err(Error::Stopped)
            },
        );
        assert_eq!(result, failed("one"));
    }

    #[test]
    fn stopped() {
        let never = |_: &mut (), _: &u8, _: &Halt| panic!("stopped before it began");
        assert_eq!(for_each(2, &[1, 2], &AtomicBool::new(true), || (), never), Err(Error::Stopped));
    }
}
