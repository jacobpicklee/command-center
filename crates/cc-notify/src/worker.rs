//! The thread that talks to Windows.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cc_base::Callback;
use windows::Foundation::{AsyncOperationCompletedHandler, IAsyncOperation};
use windows::UI::Notifications::Management::{
    UserNotificationListener as Listener, UserNotificationListenerAccessStatus as Status,
};
use windows::UI::Notifications::{KnownNotificationBindings, NotificationKinds, UserNotification};
use windows::Win32::Foundation::{E_ABORT, ERROR_TIMEOUT};
use windows::core::{HSTRING, Result, RuntimeType};

use crate::com::Com;
use crate::toast::{self, Toast};
use crate::{Access, Note, activate, logo};

const MAX_NOTES: usize = 100;
/// Changes within this time are read once.
const BURST: Duration = Duration::from_millis(100);
/// A Windows call that takes longer counts as failed, so the worker cannot hang for good.
const PATIENCE: Duration = Duration::from_secs(15);

pub enum Cmd {
    Refresh,
    Remove(u32),
    Clear,
    Activate(u32),
    Stop,
}

/// What other threads see of the worker.
pub struct Shared {
    access: Mutex<Access>,
    /// A refresh is in the queue, so another one would add nothing.
    queued: AtomicBool,
    stopped: AtomicBool,
}

impl Default for Shared {
    fn default() -> Self {
        Self { access: Mutex::new(Access::Pending), queued: AtomicBool::new(false), stopped: AtomicBool::new(false) }
    }
}

impl Shared {
    pub fn request_refresh(&self, tx: &Sender<Cmd>) {
        if !self.queued.swap(true, Ordering::AcqRel) {
            let _ = tx.send(Cmd::Refresh);
        }
    }

    pub fn access(&self) -> Access {
        *self.access.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn set_access(&self, access: Access) {
        *self.access.lock().unwrap_or_else(|e| e.into_inner()) = access;
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }
}

/// A note with what is needed to open it, and what never changes for its id and is slow to ask for.
#[derive(Clone)]
struct Entry {
    note: Note,
    launch: String,
    activation: String,
    family: String,
    logo_src: Option<String>,
}

/// Runs until `Cmd::Stop`.
pub fn run(shared: &Shared, tx: &Sender<Cmd>, rx: &Receiver<Cmd>, on_change: &Callback<Vec<Note>>) {
    let ended = cc_base::no_panic(false, || {
        serve(shared, tx, rx, on_change);
        true
    });
    if !ended {
        cc_base::log!("the worker panicked, notifications no longer update");
        shared.set_access(Access::Failed);
    }
}

fn serve(shared: &Shared, tx: &Sender<Cmd>, rx: &Receiver<Cmd>, on_change: &Callback<Vec<Note>>) {
    let _com = Com::mta();
    let mut entries: Vec<Entry> = Vec::new();
    let mut due: Option<Instant> = None;
    loop {
        let cmd = match due {
            None => rx.recv().unwrap_or(Cmd::Stop),
            Some(at) => match rx.recv_timeout(at.saturating_duration_since(Instant::now())) {
                Ok(cmd) => cmd,
                Err(RecvTimeoutError::Disconnected) => Cmd::Stop,
                Err(RecvTimeoutError::Timeout) => {
                    due = None;
                    // Cleared before reading, so a change during the read asks for another one.
                    shared.queued.store(false, Ordering::Release);
                    refresh(shared, &mut entries, on_change);
                    continue;
                }
            },
        };
        let result = match cmd {
            Cmd::Stop => return,
            Cmd::Refresh => {
                due.get_or_insert_with(|| Instant::now() + BURST);
                Ok(())
            }
            Cmd::Remove(id) => remove(&mut entries, id),
            Cmd::Clear => clear(&mut entries),
            Cmd::Activate(id) => {
                if let Some(entry) = entries.iter().find(|e| e.note.id == id) {
                    open(entry.clone(), tx.clone());
                }
                Ok(())
            }
        };
        if let Err(e) = result {
            cc_base::log!("removing notifications failed: {e}");
        }
        if matches!(cmd, Cmd::Remove(_) | Cmd::Clear) {
            // Reading the list takes Windows over half a second, so show the result first and check it after.
            on_change(notes(&entries));
            shared.request_refresh(tx);
        }
    }
}

fn refresh(shared: &Shared, entries: &mut Vec<Entry>, on_change: &Callback<Vec<Note>>) {
    let before = shared.access();
    let (access, new) = match read(shared, entries) {
        Ok(Some(new)) => (Access::Allowed, Some(new)),
        Ok(None) => (Access::Denied, Some(Vec::new())),
        Err(_) if shared.stopped() => return,
        Err(e) => {
            cc_base::log!("notifications could not be read: {e}");
            (Access::Failed, None)
        }
    };
    let mut changed = access != before;
    if let Some(new) = new {
        changed |= !new.iter().map(|e| &e.note).eq(entries.iter().map(|e| &e.note));
        *entries = new;
    }
    if changed && !shared.stopped() {
        shared.set_access(access);
        on_change(notes(entries));
    }
}

fn notes(entries: &[Entry]) -> Vec<Note> {
    entries.iter().map(|e| e.note.clone()).collect()
}

/// `None` while the user has notification access turned off.
fn read(shared: &Shared, old: &[Entry]) -> Result<Option<Vec<Entry>>> {
    let listener = Listener::Current()?;
    let mut status = listener.GetAccessStatus()?;
    if status == Status::Unspecified {
        status = wait(&listener.RequestAccessAsync()?)?;
    }
    if status != Status::Allowed {
        return Ok(None);
    }
    let mut found: Vec<(u32, i64, UserNotification)> =
        wait(&listener.GetNotificationsAsync(NotificationKinds::Toast)?)?
            .into_iter()
            .filter_map(|n| Some((n.Id().ok()?, n.CreationTime().ok()?.universal_time, n)))
            .collect();
    found.sort_by_key(|&(id, ticks, _)| std::cmp::Reverse((ticks, id)));
    found.truncate(MAX_NOTES);

    let mut entries = Vec::with_capacity(found.len());
    for (id, ticks, notification) in &found {
        if shared.stopped() {
            return Err(E_ABORT.into());
        }
        let known = old.iter().find(|e| e.note.id == *id);
        entries.push((sender(notification, known), texts(notification), *ticks, known));
    }
    let mut counts: HashMap<String, usize> = HashMap::new();
    for (sender, ..) in &entries {
        *counts.entry(sender.aumid.clone()).or_default() += 1;
    }
    let mut history: HashMap<String, Vec<Toast>> = counts
        .into_iter()
        .map(|(aumid, count)| {
            let h = toast::history(&aumid, count);
            (aumid, h)
        })
        .collect();

    let mut new: Vec<Entry> = entries
        .into_iter()
        .zip(&found)
        .map(|((sender, texts, ticks, known), (id, ..))| {
            let toast = history.get_mut(&sender.aumid).and_then(|h| toast::take_match(h, &texts)).unwrap_or_default();
            entry(*id, sender, &texts, from_ticks(ticks), toast, known)
        })
        .collect();
    new.sort_by_key(|e| std::cmp::Reverse(e.note.time));
    Ok(Some(new))
}

fn entry(id: u32, sender: App, texts: &[String], arrived: SystemTime, toast: Toast, known: Option<&Entry>) -> Entry {
    let (title, body) = toast::title_and_body(texts, &toast.grouped);
    let kept = known.filter(|k| k.logo_src == toast.logo).and_then(|k| k.note.logo.clone());
    let logo = kept.or_else(|| logo::load(toast.logo.as_deref()?, &sender.aumid, &sender.family));
    Entry {
        note: Note {
            id,
            app: sender.app,
            aumid: sender.aumid,
            title,
            body,
            attribution: toast.attribution,
            // The app may say when it really happened. A time in the future would stay on top for ever.
            time: toast.time.map_or(arrived, |t| t.min(arrived)),
            logo,
        },
        launch: toast.launch,
        activation: toast.activation,
        family: sender.family,
        logo_src: toast.logo,
    }
}

#[derive(Default)]
struct App {
    app: String,
    aumid: String,
    family: String,
}

/// Slow, as it asks another process, so asked once per notification.
fn sender(notification: &UserNotification, known: Option<&Entry>) -> App {
    if let Some(Entry { note, family, .. }) = known {
        return App { app: note.app.clone(), aumid: note.aumid.clone(), family: family.clone() };
    }
    // Senders without a registered AUMID fail here with E_NOTIMPL.
    let Ok(info) = notification.AppInfo() else { return App::default() };
    let text = |s: Result<HSTRING>| s.unwrap_or_default().to_string_lossy();
    App {
        app: text(info.DisplayInfo().and_then(|d| d.DisplayName())),
        aumid: text(info.AppUserModelId()),
        family: text(info.PackageFamilyName()),
    }
}

/// The lines of the toast without the attribution. An empty element comes back as a space.
fn texts(notification: &UserNotification) -> Vec<String> {
    let elements = || {
        let name = KnownNotificationBindings::ToastGeneric()?;
        notification.Notification()?.Visual()?.GetBinding(&name)?.GetTextElements()
    };
    let Ok(elements) = elements() else { return Vec::new() };
    let lines = elements.into_iter().filter_map(|t| Some(t.Text().ok()?.to_string_lossy().trim().to_string()));
    lines.filter(|t| !t.is_empty()).collect()
}

fn remove(entries: &mut Vec<Entry>, id: u32) -> Result<()> {
    Listener::Current()?.RemoveNotification(id)?;
    entries.retain(|e| e.note.id != id);
    Ok(())
}

/// One by one: `ClearNotifications` fails for a program without package identity. Removes what the user was shown,
/// not a toast that arrived a moment ago, unless the list was cut off.
fn clear(entries: &mut Vec<Entry>) -> Result<()> {
    let listener = Listener::Current()?;
    let mut ids: Vec<u32> = entries.iter().map(|e| e.note.id).collect();
    if ids.len() == MAX_NOTES {
        let all = wait(&listener.GetNotificationsAsync(NotificationKinds::Toast)?)?;
        ids = all.into_iter().filter_map(|n| n.Id().ok()).collect();
    }
    entries.clear();
    let mut result = Ok(());
    for id in ids {
        // One that is already gone must not keep the rest.
        result = result.and(listener.RemoveNotification(id));
    }
    result
}

/// On a thread of its own: the app may have to start first, and the list must not wait for that.
fn open(entry: Entry, tx: Sender<Cmd>) {
    let spawned = std::thread::Builder::new().name("cc-notify-open".into()).spawn(move || {
        let _com = Com::sta();
        if activate::open(&entry.note.aumid, &entry.launch, &entry.activation) {
            let _ = tx.send(Cmd::Remove(entry.note.id));
        } else {
            cc_base::log!("nothing to open for a notification of {:?}", entry.note.aumid);
        }
    });
    if let Err(e) = spawned {
        cc_base::log!("no thread to open a notification: {e}");
    }
}

fn wait<T: RuntimeType>(operation: &IAsyncOperation<T>) -> Result<T> {
    let (tx, rx) = mpsc::channel();
    operation.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        let _ = tx.send(());
        Ok(())
    }))?;
    if rx.recv_timeout(PATIENCE).is_err() {
        let _ = operation.Cancel();
        return Err(ERROR_TIMEOUT.to_hresult().into());
    }
    operation.GetResults()
}

/// WinRT counts 100 ns steps since 1601.
fn from_ticks(ticks: i64) -> SystemTime {
    let since_1970 = ticks.saturating_sub(116_444_736_000_000_000).max(0) as u64;
    UNIX_EPOCH + Duration::from_micros(since_1970 / 10)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;

    fn sample(toast: Toast, known: Option<&Entry>) -> Entry {
        let sender = App { app: "App".into(), aumid: "App.Id".into(), family: String::new() };
        entry(7, sender, &["T".into(), "a".into(), "b".into()], from_ticks(133_000_000_000_000_000), toast, known)
    }

    #[test]
    fn maps_a_note() {
        let arrived = from_ticks(133_000_000_000_000_000);
        let hour = Duration::from_secs(3600);
        let e = sample(Toast { attribution: "via x".into(), time: Some(arrived - hour), ..Default::default() }, None);
        assert_eq!((e.note.id, e.note.title.as_str(), e.note.body.as_str()), (7, "T", "a\nb"));
        assert_eq!((e.note.app.as_str(), e.note.attribution.as_str()), ("App", "via x"));
        assert_eq!(e.note.time, arrived - hour);
        // Without a match in the history the note still shows, and a time in the future is not believed.
        assert_eq!(sample(Toast::default(), None).note.time, arrived);
        assert_eq!(sample(Toast { time: Some(arrived + hour), ..Default::default() }, None).note.time, arrived);
    }

    #[test]
    fn decoded_logo_is_kept_while_its_source_is_the_same() {
        let toast = |src: &str| Toast { logo: Some(src.into()), ..Default::default() };
        let image = cc_base::Image { w: 1, h: 1, bgra: vec![1, 2, 3, 255] };
        let mut known = sample(toast("gone.png"), None);
        assert_eq!(known.note.logo, None);
        known.note.logo = Some(image.clone());
        assert_eq!(sample(toast("gone.png"), Some(&known)).note.logo, Some(image));
        assert_eq!(sample(toast("other.png"), Some(&known)).note.logo, None);
    }

    #[test]
    fn ticks() {
        assert_eq!(from_ticks(116_444_736_000_000_000), UNIX_EPOCH);
        assert_eq!(from_ticks(116_444_736_010_000_000), UNIX_EPOCH + Duration::from_secs(1));
        assert_eq!(from_ticks(0), UNIX_EPOCH);
        assert_eq!(from_ticks(i64::MIN), UNIX_EPOCH);
        from_ticks(i64::MAX);
    }

    #[test]
    fn refresh_requests_are_queued_once() {
        let shared = Arc::new(Shared::default());
        let (tx, rx) = mpsc::channel();
        for _ in 0..50 {
            shared.request_refresh(&tx);
        }
        assert_eq!(rx.try_iter().count(), 1);
    }
}
