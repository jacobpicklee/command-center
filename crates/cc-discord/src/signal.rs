//! Two ways to interrupt a thread that waits for Discord: there is something to do, or it should end.

use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects};
use windows::core::Result;

pub struct Signal(OwnedHandle);

impl Signal {
    /// `stays`: once set, it is set for ever. Otherwise the first wait that sees it uses it up.
    pub fn new(stays: bool) -> Result<Signal> {
        let handle = unsafe { CreateEventW(None, stays, false, None) }?;
        Ok(Signal(unsafe { OwnedHandle::from_raw_handle(handle.0) }))
    }

    pub fn set(&self) {
        let _ = unsafe { SetEvent(self.handle()) };
    }

    pub fn handle(&self) -> HANDLE {
        HANDLE(self.0.as_raw_handle())
    }
}

#[derive(Clone)]
pub struct Signals {
    pub stop: Arc<Signal>,
    pub wake: Arc<Signal>,
}

impl Signals {
    pub fn new() -> Result<Signals> {
        Ok(Signals { stop: Arc::new(Signal::new(true)?), wake: Arc::new(Signal::new(false)?) })
    }

    pub fn stopped(&self) -> bool {
        wait(&[self.stop.handle()], Some(Instant::now())) == Some(0)
    }
}

/// Which of them was set first in the list, or `None` when the time is up. Without a time it waits for as long as it
/// takes.
pub fn wait(handles: &[HANDLE], until: Option<Instant>) -> Option<usize> {
    let left = until.map_or(u32::MAX, |until| {
        // Rounded up, or the last part of a millisecond would be spent in a busy loop.
        let left = until.saturating_duration_since(Instant::now()).as_micros().div_ceil(1000);
        left.min(u128::from(u32::MAX - 1)) as u32
    });
    let which = unsafe { WaitForMultipleObjects(handles, false, left) }.0.wrapping_sub(WAIT_OBJECT_0.0) as usize;
    (which < handles.len()).then_some(which)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn a_wake_counts_once_and_a_stop_for_ever() {
        let signals = Signals::new().unwrap();
        let both = [signals.stop.handle(), signals.wake.handle()];
        let now = || Some(Instant::now());
        assert_eq!(wait(&both, now()), None);
        signals.wake.set();
        assert_eq!(wait(&both, None), Some(1));
        assert_eq!(wait(&both, now()), None);
        assert!(!signals.stopped());
        signals.stop.set();
        assert_eq!(wait(&both, None), Some(0));
        assert!(signals.stopped() && signals.stopped());
    }

    #[test]
    fn another_thread_ends_a_wait() {
        let signals = Signals::new().unwrap();
        let other = signals.clone();
        let thread = std::thread::spawn(move || wait(&[other.stop.handle()], None));
        std::thread::sleep(Duration::from_millis(20));
        signals.stop.set();
        assert_eq!(thread.join().unwrap(), Some(0));
    }
}
