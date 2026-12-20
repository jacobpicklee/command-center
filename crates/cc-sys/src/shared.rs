//! What the services have in common: a last-reported value and a worker thread.

use std::sync::Mutex;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cc_base::{Callback, keep_mta, log, no_panic};
use windows::core::Result;

/// Remembers what was last reported, so the callback only hears about differences.
pub(crate) struct Latest<T> {
    value: Mutex<Option<T>>,
    on_change: Callback<T>,
}

impl<T: Clone + PartialEq> Latest<T> {
    pub fn new(on_change: Callback<T>) -> Self {
        Self { value: Mutex::new(None), on_change }
    }

    /// Writers must not race each other: callbacks would arrive out of order.
    pub fn set(&self, new: T) {
        {
            let mut value = self.value.lock().unwrap_or_else(|e| e.into_inner());
            if value.as_ref() == Some(&new) {
                return;
            }
            *value = Some(new.clone());
        }
        no_panic((), || (self.on_change)(new));
    }

    pub fn get(&self) -> Option<T> {
        self.value.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

/// A thread in the multithreaded apartment that owns a service's COM objects and works through messages.
/// Dropping it sends the stop message and waits for the thread to unregister and leave.
pub(crate) struct Worker<M: Send + 'static> {
    tx: Sender<M>,
    stop: Option<M>,
    done: Receiver<()>,
    thread: Option<JoinHandle<()>>,
}

impl<M: Send + 'static> Worker<M> {
    /// `run` gets a sender to hand to Windows callbacks and must return when it receives `stop`.
    pub fn spawn(name: &str, stop: M, run: impl FnOnce(Sender<M>, Receiver<M>) + Send + 'static) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let (alive, done) = mpsc::channel::<()>();
        let sender = tx.clone();
        let thread = thread::Builder::new().name(name.into()).spawn(move || {
            let _alive = alive; // dropped when the thread ends, however it ends
            keep_mta();
            no_panic((), || run(sender, rx));
        })?;
        Ok(Self { tx, stop: Some(stop), done, thread: Some(thread) })
    }

    pub fn send(&self, message: M) {
        let _ = self.tx.send(message);
    }
}

impl<M: Send + 'static> Drop for Worker<M> {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            self.send(stop);
        }
        let Some(thread) = self.thread.take() else { return };
        // A Windows call that never returns must not freeze the thread that is shutting down.
        if self.done.recv_timeout(Duration::from_secs(3)) == Err(RecvTimeoutError::Timeout) {
            log!("{:?} did not stop in time; leaving it behind", thread.thread().name());
            return;
        }
        let _ = thread.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn reports_the_first_value_and_then_only_changes() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        let latest = Latest::new(Arc::new(move |v: Option<u8>| log.lock().unwrap().push(v)));
        assert_eq!(latest.get(), None);
        for v in [None, None, Some(1), Some(1), None] {
            latest.set(v);
        }
        assert_eq!(*seen.lock().unwrap(), [None, Some(1), None]);
        assert_eq!(latest.get(), Some(None));
    }

    #[test]
    fn a_panicking_callback_does_not_escape() {
        let latest = Latest::new(Arc::new(|_: u8| panic!("expected in test")));
        latest.set(1);
        assert_eq!(latest.get(), Some(1));
    }

    #[test]
    fn dropping_a_worker_stops_and_joins_it() {
        let stopped = Arc::new(AtomicBool::new(false));
        let flag = stopped.clone();
        let worker = Worker::spawn("test", 0u8, move |_, rx| {
            while rx.recv().is_ok_and(|m| m != 0) {}
            flag.store(true, Ordering::SeqCst);
        })
        .unwrap();
        worker.send(1);
        drop(worker);
        assert!(stopped.load(Ordering::SeqCst));
    }
}
