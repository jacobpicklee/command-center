//! What Windows says is playing (System Media Transport Controls).
//!
//! Only the session Windows calls current is followed. Nothing here ever waits for a player: async results
//! come back to the worker as messages, so a hung player cannot hang us.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use cc_base::{Callback, Image, log, no_panic};
use windows::Foundation::TypedEventHandler;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus as PlaybackStatus,
};
use windows::core::{Result, RuntimeType};

use crate::shared::{Latest, Worker};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// Never empty: a player that reports no title is named after its app.
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
    /// The player's picture for this title, 192 px at most. Often comes a moment after the title.
    pub cover: Option<Arc<Image>>,
}

#[derive(Clone, Copy)]
enum Command {
    Toggle,
    Next,
    Previous,
}

enum Msg {
    Manager(Result<Manager>),
    SessionsChanged,
    PlaybackChanged,
    TrackChanged,
    /// Title and artist, for the request with this number.
    Track(u64, String, String),
    Do(Command),
    Stop,
}

pub struct Media {
    worker: Worker<Msg>,
}

impl Media {
    /// Calls back with `None` while nothing has a media session.
    pub fn start(on_change: Callback<Option<State>>) -> Result<Media> {
        let latest = Arc::new(Latest::new(on_change));
        let worker = Worker::spawn("cc-media", Msg::Stop, move |tx, rx| run(tx, rx, &latest))?;
        Ok(Media { worker })
    }

    pub fn toggle(&self) {
        self.worker.send(Msg::Do(Command::Toggle));
    }

    pub fn next(&self) {
        self.worker.send(Msg::Do(Command::Next));
    }

    pub fn prev(&self) {
        self.worker.send(Msg::Do(Command::Previous));
    }
}

/// How long a new session may take to name its track before it is shown without one.
const PATIENCE: Duration = Duration::from_secs(1);

fn run(tx: Sender<Msg>, rx: Receiver<Msg>, latest: &Latest<Option<State>>) {
    let mut watch = Watch { tx: tx.clone(), manager: None, current: None, track: None, request: 0, deadline: None };
    watch.deadline = Some(Instant::now() + Duration::from_secs(3));
    let request = Manager::RequestAsync()
        .and_then(|op| op.when(move |manager| no_panic((), || drop(tx.send(Msg::Manager(manager))))));
    if let Err(e) = request {
        log!("media controls are unavailable: {e}");
        watch.deadline = None;
        latest.set(None);
    }
    loop {
        let message = match watch.deadline {
            Some(deadline) => rx.recv_timeout(deadline.saturating_duration_since(Instant::now())),
            None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        match message {
            Ok(Msg::Stop) | Err(RecvTimeoutError::Disconnected) => return,
            Ok(Msg::Manager(Ok(manager))) => watch.attach(manager),
            Ok(Msg::Manager(Err(e))) => {
                log!("media controls are unavailable: {e}");
                watch.deadline = None;
            }
            Ok(Msg::SessionsChanged) => watch.follow_current(),
            Ok(Msg::PlaybackChanged) => {}
            Ok(Msg::TrackChanged) => watch.request_track(),
            Ok(Msg::Track(request, title, artist)) if request == watch.request => {
                watch.track = Some((title, artist));
                watch.deadline = None;
            }
            Ok(Msg::Track(..)) => {}
            Ok(Msg::Do(command)) => watch.perform(command),
            Err(RecvTimeoutError::Timeout) => {
                watch.deadline = None;
                if watch.current.is_some() {
                    watch.track.get_or_insert_default();
                }
            }
        }
        // While a deadline runs and the track is unknown, the old report stands.
        if watch.deadline.is_none() || watch.track.is_some() {
            latest.set(watch.state());
        }
    }
}

/// The manager with its two event registrations.
struct Watching {
    manager: Manager,
    sessions_token: Option<i64>,
    current_token: Option<i64>,
}

impl Drop for Watching {
    fn drop(&mut self) {
        if let Some(token) = self.sessions_token {
            let _ = self.manager.RemoveSessionsChanged(token);
        }
        if let Some(token) = self.current_token {
            let _ = self.manager.RemoveCurrentSessionChanged(token);
        }
    }
}

/// The followed session with its two event registrations.
struct Current {
    session: Session,
    app: String,
    playback_token: Option<i64>,
    track_token: Option<i64>,
}

impl Drop for Current {
    fn drop(&mut self) {
        // Both fail harmlessly once the player has closed.
        if let Some(token) = self.playback_token {
            let _ = self.session.RemovePlaybackInfoChanged(token);
        }
        if let Some(token) = self.track_token {
            let _ = self.session.RemoveMediaPropertiesChanged(token);
        }
    }
}

struct Watch {
    tx: Sender<Msg>,
    manager: Option<Watching>,
    current: Option<Current>,
    /// Title and artist of the current session, once known.
    track: Option<(String, String)>,
    /// Numbers the track requests; only the newest answer counts.
    request: u64,
    deadline: Option<Instant>,
}

/// An event handler that only posts a message.
fn post<S, A>(tx: &Sender<Msg>, message: fn() -> Msg) -> TypedEventHandler<S, A>
where
    S: RuntimeType + 'static,
    A: RuntimeType + 'static,
{
    let tx = tx.clone();
    TypedEventHandler::new(move |_, _| {
        no_panic((), || drop(tx.send(message())));
        Ok(())
    })
}

impl Watch {
    fn attach(&mut self, manager: Manager) {
        let sessions_token = manager.SessionsChanged(&post(&self.tx, || Msg::SessionsChanged)).ok();
        let current_token = manager.CurrentSessionChanged(&post(&self.tx, || Msg::SessionsChanged)).ok();
        self.manager = Some(Watching { manager, sessions_token, current_token });
        self.deadline = None;
        self.follow_current();
    }

    /// Follows the current session, or the first one if Windows names none.
    fn follow_current(&mut self) {
        let session = self
            .manager
            .as_ref()
            .and_then(|w| w.manager.GetCurrentSession().ok().or_else(|| w.manager.GetSessions().ok()?.GetAt(0).ok()));
        let old = self.current.take();
        let Some(session) = session else {
            self.track = None;
            self.deadline = None;
            return;
        };
        let app = session.SourceAppUserModelId().map(|s| s.to_string_lossy()).unwrap_or_default();
        // The same app keeps its title on screen until the new read arrives.
        if old.as_ref().is_none_or(|old| old.app != app) {
            self.track = None;
            self.deadline = Some(Instant::now() + PATIENCE);
        }
        drop(old); // unregister before registering again: it may be the very same session
        let playback_token = session.PlaybackInfoChanged(&post(&self.tx, || Msg::PlaybackChanged)).ok();
        let track_token = session.MediaPropertiesChanged(&post(&self.tx, || Msg::TrackChanged)).ok();
        self.current = Some(Current { session, app, playback_token, track_token });
        self.request_track();
    }

    fn request_track(&mut self) {
        let Some(current) = &self.current else { return };
        self.request += 1;
        let (tx, request) = (self.tx.clone(), self.request);
        let sent = current.session.TryGetMediaPropertiesAsync().and_then(|op| {
            op.when(move |properties| {
                no_panic((), || {
                    // A player that is still starting answers with an error and sends another event later.
                    let Ok(p) = properties else { return };
                    let title = p.Title().map(|s| s.to_string_lossy()).unwrap_or_default();
                    let artist = p.Artist().map(|s| s.to_string_lossy()).unwrap_or_default();
                    let _ = tx.send(Msg::Track(request, title, artist));
                })
            })
        });
        if let Err(e) = sent {
            log!("cannot ask {} for its track: {e}", current.app);
        }
    }

    fn state(&self) -> Option<State> {
        let current = self.current.as_ref()?;
        let info = current.session.GetPlaybackInfo().ok();
        let controls = info.as_ref().and_then(|i| i.Controls().ok());
        let (title, artist) = self.track.clone().unwrap_or_default();
        Some(State {
            title: title_or_app(title, &current.app),
            artist,
            playing: info.is_some_and(|i| i.PlaybackStatus().ok() == Some(PlaybackStatus::Playing)),
            can_prev: controls.as_ref().is_some_and(|c| c.IsPreviousEnabled().unwrap_or(false)),
            can_next: controls.as_ref().is_some_and(|c| c.IsNextEnabled().unwrap_or(false)),
            cover: None,
        })
    }

    fn perform(&self, command: Command) {
        let Some(Current { session, app, .. }) = &self.current else { return };
        // The player answers later, through the playback event.
        let result = match command {
            Command::Toggle => session.TryTogglePlayPauseAsync(),
            Command::Next => session.TrySkipNextAsync(),
            Command::Previous => session.TrySkipPreviousAsync(),
        };
        if let Err(e) = result {
            log!("cannot control {app}: {e}");
        }
    }
}

fn title_or_app(title: String, app: &str) -> String {
    if title.trim().is_empty() { app_name(app) } else { title }
}

/// A readable name from an app user model id: `Spotify.exe`, `Publisher.App_hash!Id`, a path, or a bare hash.
fn app_name(id: &str) -> String {
    let base = match id.split_once('!') {
        // Packaged apps: the family name says more than the id after `!`, which is often just "App".
        Some((family, _)) => {
            let name = family.rsplit_once('_').map_or(family, |(name, _)| name);
            name.rsplit('.').next().unwrap_or(name)
        }
        None => {
            let file = id.rsplit(['\\', '/']).next().unwrap_or(id);
            match file.len().checked_sub(4).and_then(|at| file.split_at_checked(at)) {
                Some((stem, ext)) if ext.eq_ignore_ascii_case(".exe") => stem,
                _ => file,
            }
        }
    };
    let hash = base.len() >= 8 && base.bytes().all(|b| b.is_ascii_hexdigit());
    if base.is_empty() || hash { "Media".into() } else { base.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_apps_from_their_ids() {
        for (id, name) in [
            ("Spotify.exe", "Spotify"),
            ("chrome", "chrome"),
            ("C:\\Tools\\vlc.EXE", "vlc"),
            ("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "ZuneMusic"),
            ("AppleInc.AppleMusicWin_nzyj5cx40ttqa!App", "AppleMusicWin"),
            ("308046B0AF4A39CB", "Media"),
            ("", "Media"),
            ("é.ex", "é.ex"),
            ("aébc", "aébc"),
        ] {
            assert_eq!(app_name(id), name, "{id}");
        }
    }

    #[test]
    fn keeps_a_real_title() {
        assert_eq!(title_or_app("Song".into(), "Spotify.exe"), "Song");
        assert_eq!(title_or_app("  ".into(), "Spotify.exe"), "Spotify");
    }
}
