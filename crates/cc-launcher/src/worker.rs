//! A thread that works through the newest batch of jobs it was given and forgets older ones. It ends,
//! releasing its state, when the sender is dropped.

use std::collections::VecDeque;
use std::sync::mpsc::{Sender, TryRecvError, channel};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

pub fn start<J: Send + 'static, S: Default + 'static>(
    name: &str,
    mut work: impl FnMut(&mut S, J) + Send + 'static,
) -> Option<Sender<Vec<J>>> {
    // Otherwise COM shuts down with the last worker and loads again for every panel.
    cc_base::keep_mta();
    let (send, receive) = channel::<Vec<J>>();
    let spawned = std::thread::Builder::new().name(name.into()).spawn(move || {
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut state = S::default();
        let mut jobs = VecDeque::new();
        loop {
            if jobs.is_empty() {
                let Ok(batch) = receive.recv() else { break };
                jobs = batch.into();
            }
            match receive.try_recv() {
                Ok(newer) => {
                    jobs = newer.into();
                    continue;
                }
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) => {}
            }
            if let Some(job) = jobs.pop_front() {
                cc_base::no_panic((), || work(&mut state, job));
            }
        }
        // What holds COM objects goes before COM does.
        drop(state);
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
    });
    match spawned {
        Ok(_) => Some(send),
        Err(e) => {
            cc_core::log!("no {name} thread: {e}");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn newer_batches_replace_older_ones() {
        let (done, seen) = mpsc::channel();
        let (go, wait) = mpsc::channel::<()>();
        let (begun, first) = mpsc::channel();
        let jobs = start("test", move |_: &mut (), job: u32| {
            if job == 1 {
                let _ = begun.send(());
                let _ = wait.recv();
            }
            let _ = done.send(job);
        })
        .unwrap();
        let next = || seen.recv_timeout(Duration::from_secs(5));
        jobs.send(vec![1, 2, 3]).unwrap();
        first.recv_timeout(Duration::from_secs(5)).unwrap();
        jobs.send(vec![4]).unwrap();
        jobs.send(vec![5, 6]).unwrap();
        go.send(()).unwrap();
        assert_eq!((next(), next(), next()), (Ok(1), Ok(5), Ok(6)));
        drop(jobs);
        assert!(seen.recv_timeout(Duration::from_secs(5)).is_err(), "the thread has ended");
    }
}
