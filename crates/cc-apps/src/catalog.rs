//! The list of apps, loaded and kept current by one worker thread.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, Weak};
use std::thread::JoinHandle;

use cc_base::Callback;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{CreateEventW, SetEvent};
use windows::core::{Error, Result};

use crate::com::Com;
use crate::scan::{Entry, scan_apart};
use crate::{App, watch, window};

/// The worker in use. Several modules want the apps at once, and one list in memory is enough.
static RUNNING: Mutex<Weak<Worker>> = Mutex::new(Weak::new());
static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Snapshot {
    entries: Vec<Entry>,
    apps: Arc<Vec<App>>,
}

#[derive(Default)]
struct Shared {
    snapshot: RwLock<Arc<Snapshot>>,
    listeners: Mutex<Listeners>,
}

#[derive(Default)]
struct Listeners {
    loaded: bool,
    all: Vec<(usize, Callback<()>)>,
}

impl Shared {
    fn listeners(&self) -> MutexGuard<'_, Listeners> {
        self.listeners.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn snapshot(&self) -> Arc<Snapshot> {
        self.snapshot.read().unwrap_or_else(|e| e.into_inner()).clone()
    }

    /// A failed scan keeps the old list.
    fn reload(&self) {
        let changed = match scan_apart() {
            Ok(entries) => {
                let apps: Vec<App> = entries.iter().map(|e| e.app.clone()).collect();
                let changed = *self.snapshot().apps != apps;
                let next = Arc::new(Snapshot { entries, apps: Arc::new(apps) });
                *self.snapshot.write().unwrap_or_else(|e| e.into_inner()) = next;
                changed
            }
            Err(e) => {
                cc_base::log!("reading the app list: {e}");
                false
            }
        };
        let due = {
            let mut listeners = self.listeners();
            let first = !std::mem::replace(&mut listeners.loaded, true);
            if first || changed { listeners.all.clone() } else { Vec::new() }
        };
        for (_, on_change) in due {
            on_change(());
        }
    }
}

/// Cheap to clone. Every `start` shares one worker, which stops when the last catalog is dropped.
#[derive(Clone)]
pub struct Catalog {
    listener: Arc<Listener>,
}

/// One `start` and its clones.
struct Listener {
    id: usize,
    worker: Arc<Worker>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        let mut listeners = self.worker.shared.listeners();
        let mine = listeners.all.iter().position(|(id, _)| *id == self.id).map(|i| listeners.all.swap_remove(i));
        drop(listeners);
        // What it captured may run code of its own when freed, so not under the lock.
        drop(mine);
    }
}

impl Catalog {
    /// Returns at once, usually with an empty list. `on_change` runs after the first load, and again whenever
    /// the apps change, on any thread. It must not own a clone of the catalog, or the worker never stops.
    pub fn start(on_change: Callback<()>) -> Result<Catalog> {
        let worker = {
            let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
            match running.upgrade() {
                Some(worker) => worker,
                None => {
                    let worker = Arc::new(Worker::spawn()?);
                    *running = Arc::downgrade(&worker);
                    worker
                }
            }
        };
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let loaded = {
            let mut listeners = worker.shared.listeners();
            listeners.all.push((id, on_change.clone()));
            listeners.loaded
        };
        if loaded {
            on_change(());
        }
        Ok(Catalog { listener: Arc::new(Listener { id, worker }) })
    }

    /// Sorted by name.
    pub fn all(&self) -> Arc<Vec<App>> {
        self.snapshot().apps.clone()
    }

    pub fn by_id(&self, id: &str) -> Option<App> {
        self.snapshot().apps.iter().find(|a| a.id == id).cloned()
    }

    /// The app a window belongs to, from its process path and its AppUserModelID if it has one.
    pub fn for_window(&self, exe: &Path, aumid: Option<&str>) -> Option<App> {
        window::find(&self.snapshot().entries, exe, aumid).cloned()
    }

    fn snapshot(&self) -> Arc<Snapshot> {
        self.listener.worker.shared.snapshot()
    }
}

struct Worker {
    shared: Arc<Shared>,
    stop: isize,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    fn spawn() -> Result<Worker> {
        let stop = unsafe { CreateEventW(None, true, false, None)? }.0 as isize;
        let mut worker = Worker { shared: Arc::default(), stop, thread: None };
        let shared = worker.shared.clone();
        let thread = std::thread::Builder::new().name("cc-apps".into()).spawn(move || {
            let _com = Com::init();
            watch::run(HANDLE(stop as _), || cc_base::no_panic((), || shared.reload()));
        });
        worker.thread = Some(thread.map_err(|_| Error::from_thread())?);
        Ok(worker)
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let stop = HANDLE(self.stop as _);
        unsafe {
            let _ = SetEvent(stop);
        }
        if let Some(thread) = self.thread.take() {
            // Dropped from inside `on_change`: the worker cannot wait for itself, and still uses the event.
            if thread.thread().id() == std::thread::current().id() {
                return;
            }
            let _ = thread.join();
        }
        unsafe {
            let _ = CloseHandle(stop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{self, Receiver};
    use std::time::{Duration, Instant};

    fn start() -> (Catalog, Receiver<()>) {
        let (send, receive) = mpsc::channel();
        let catalog = Catalog::start(Arc::new(move |()| {
            let _ = send.send(());
        }))
        .unwrap();
        (catalog, receive)
    }

    #[test]
    fn one_worker_serves_every_catalog_and_stops_with_the_last() {
        let (first, changed) = start();
        changed.recv_timeout(Duration::from_secs(30)).expect("first load");
        let apps = first.all();
        assert!(!apps.is_empty());
        assert_eq!(first.by_id(&apps[0].id).as_ref(), Some(&apps[0]));
        assert_eq!(first.by_id("no such app"), None);

        let (second, changed) = start();
        changed.recv_timeout(Duration::ZERO).expect("a later catalog hears at once that the apps are there");
        assert!(Arc::ptr_eq(&second.all(), &apps), "one list in memory");
        let worker = Arc::downgrade(&first.listener.worker);
        drop(first);
        assert_eq!(worker.upgrade().unwrap().shared.listeners().all.len(), 1);
        assert!(!second.all().is_empty());

        let start = Instant::now();
        drop(second);
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        assert!(worker.upgrade().is_none(), "the worker stopped");
    }
}
