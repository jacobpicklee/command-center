//! The notifications Windows keeps in its notification center, and do not disturb.

mod activate;
mod com;
pub mod dnd;
mod logo;
mod toast;
mod wnf;
mod worker;

use std::sync::Arc;
use std::sync::mpsc::{self, Sender};
use std::time::SystemTime;

use cc_base::{Callback, Image};
use windows::core::Result;

use worker::{Cmd, Shared};

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub id: u32,
    /// Display name of the sender. Empty when Windows cannot name it.
    pub app: String,
    /// Empty when the sender has no registered AUMID. Such a note can only be opened if its toast is a link.
    pub aumid: String,
    pub title: String,
    /// Every line after the first, joined with `\n`.
    pub body: String,
    /// The small "via ..." line, usually empty.
    pub attribution: String,
    pub time: SystemTime,
    /// The sender's picture, at most 32 px. `None` means: show the app's own icon.
    pub logo: Option<Image>,
}

/// Whether the list can be trusted. An empty list only means "no notifications" when this is `Allowed`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Nothing has been read yet.
    Pending,
    Allowed,
    /// Turned off in Windows' privacy settings. The list is empty.
    Denied,
    /// The last read failed. The list is the one from before.
    Failed,
}

/// All work happens on one thread, which sleeps until Windows or a method here wakes it.
pub struct Notifications {
    shared: Arc<Shared>,
    tx: Sender<Cmd>,
    _changes: Option<wnf::Subscription>,
}

impl Notifications {
    /// `on_change` gets the list, newest first: once after the start, then whenever it or `access()` changes.
    pub fn start(on_change: Callback<Vec<Note>>) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel();
        let (worker_shared, worker_tx) = (shared.clone(), tx.clone());
        std::thread::Builder::new()
            .name("cc-notify".into())
            .spawn(move || worker::run(&worker_shared, &worker_tx, &rx, &on_change))?;
        shared.request_refresh(&tx);

        let (wnf_shared, wnf_tx) = (shared.clone(), tx.clone());
        let changes = wnf::subscribe(wnf::NOTIFICATION_TOTAL, move || wnf_shared.request_refresh(&wnf_tx));
        if changes.is_none() {
            cc_base::log!("no change events from Windows, the list updates only on refresh()");
        }
        Ok(Self { shared, tx, _changes: changes })
    }

    pub fn access(&self) -> Access {
        self.shared.access()
    }

    /// Reads the list again. Call it when the panel opens, in case Windows stopped sending change events or
    /// access was granted in Settings. `on_change` stays quiet if nothing is different.
    pub fn refresh(&self) {
        self.shared.request_refresh(&self.tx);
    }

    pub fn remove(&self, id: u32) {
        self.send(Cmd::Remove(id));
    }

    pub fn clear(&self) {
        self.send(Cmd::Clear);
    }

    /// Hands the toast to its app, or opens the app if it registered nothing that takes toasts, then removes it.
    /// Call it while this process has the foreground, so the app may come forward.
    pub fn activate(&self, id: u32) {
        self.send(Cmd::Activate(id));
    }

    fn send(&self, cmd: Cmd) {
        // Fails only if the worker is gone, and then there is nothing to do.
        let _ = self.tx.send(cmd);
    }
}

impl Drop for Notifications {
    /// Does not wait: the worker may be inside a slow Windows call, and ends by itself right after it.
    fn drop(&mut self) {
        self._changes = None;
        self.shared.stop();
        self.send(Cmd::Stop);
    }
}
