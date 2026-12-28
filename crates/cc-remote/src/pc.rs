//! What the page shows, and what its buttons do. Runs on the server's threads.

use crate::access::Access;
use crate::apps::{self, App};
use crate::http::{Request, Response};
use crate::{Msg, page};
use cc_base::log;
use cc_core::Poster;
use cc_sys::audio;
use cc_sys::processes::{self, Proc};
use cc_sys::{load, session};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// Programs whose names are remembered. A PC runs about a hundred.
const MOST_NAMES: usize = 400;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Song {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

#[derive(Debug, Serialize)]
struct State {
    locked: Option<bool>,
    memory: Option<Bytes>,
    sound: Option<Sound>,
    song: Option<Song>,
    apps: Vec<App>,
}

#[derive(Debug, Serialize)]
struct Bytes {
    used: u64,
    total: u64,
}

#[derive(Clone, Debug, Serialize)]
struct Sound {
    /// 0 to 100.
    volume: u8,
    muted: bool,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
enum Order {
    /// Pauses what is playing, locks, and turns the screens off.
    Goodnight,
    ScreensOff,
    Lock,
    Sleep,
    PlayPause,
    NextTrack,
    Mute {
        on: bool,
    },
    Volume {
        to: u8,
    },
    /// Asks an app's windows to close.
    Close {
        app: String,
    },
    /// Ends its processes.
    End {
        app: String,
    },
}

pub struct Pc {
    access: Access,
    poster: Poster,
    /// `None` without an output device.
    sound: Mutex<Option<Sound>>,
    song: Mutex<Option<Song>>,
    names: Mutex<HashMap<PathBuf, String>>,
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Pc {
    pub fn new(poster: Poster) -> Pc {
        let (sound, song, names) = Default::default();
        Pc { access: Access::default(), poster, sound, song, names }
    }

    pub fn set_sound(&self, state: audio::State) {
        let volume = (state.volume * 100.0).round() as u8;
        *lock(&self.sound) = (!state.devices.is_empty()).then_some(Sound { volume, muted: state.muted });
    }

    pub fn set_song(&self, song: Option<Song>) {
        *lock(&self.song) = song;
    }

    pub fn is_playing(&self) -> bool {
        lock(&self.song).as_ref().is_some_and(|s| s.playing)
    }

    pub fn answer(&self, request: Request) -> Response {
        if let Some(refusal) = self.access.refuse(&request) {
            return refusal;
        }
        match (request.method.as_str(), request.path.as_str()) {
            ("GET", "/state") => match serde_json::to_vec(&self.state()) {
                Ok(json) => Response::ok("application/json", json),
                Err(_) => Response::error(500, "The PC could not say how it is."),
            },
            ("POST", "/do") => match serde_json::from_slice(&request.body) {
                Ok(order) => match self.follow(order) {
                    Ok(()) => Response::ok("application/json", "{}"),
                    Err(why) => Response::error(409, why),
                },
                Err(_) => Response::error(400, "The PC does not know this button. Load the page again."),
            },
            ("GET", path) => page::file(path).unwrap_or_else(|| Response::error(404, "There is nothing here.")),
            _ => Response::error(405, "This does not work here."),
        }
    }

    fn state(&self) -> State {
        State {
            locked: session::is_locked(),
            memory: load::memory().map(|m| Bytes { used: m.used, total: m.total }),
            sound: lock(&self.sound).clone(),
            song: lock(&self.song).clone(),
            apps: self.apps(&processes::list(), &cc_wins::main_windows()),
        }
    }

    fn apps(&self, procs: &[Proc], windows: &[(isize, PathBuf)]) -> Vec<App> {
        let open: Vec<PathBuf> = windows.iter().map(|(_, exe)| exe.clone()).collect();
        let folder = std::env::var_os("SystemRoot").map(PathBuf::from).unwrap_or_else(|| r"C:\Windows".into());
        let mut names = lock(&self.names);
        if names.len() > MOST_NAMES {
            names.clear();
        }
        apps::group(procs, &open, &folder, |exe| names.entry(exe.into()).or_insert_with(|| name(exe)).clone())
    }

    /// The error is for the person at the phone.
    fn follow(&self, order: Order) -> Result<(), &'static str> {
        let done = |result: windows::core::Result<()>, why| {
            result.map_err(|e| {
                log!("{why} {e}");
                why
            })
        };
        match order {
            Order::Goodnight => {
                self.poster.send(Msg::Goodnight);
                done(session::lock(), "The PC could not be locked.")
            }
            Order::ScreensOff => done(session::screens_off(), "The screens could not be turned off."),
            Order::Lock => done(session::lock(), "The PC could not be locked."),
            Order::Sleep => self.send(Msg::Sleep),
            Order::PlayPause => self.send(Msg::PlayPause),
            Order::NextTrack => self.send(Msg::NextTrack),
            Order::Mute { on } => self.send(Msg::Mute(on)),
            Order::Volume { to } => self.send(Msg::Volume(f32::from(to.min(100)) / 100.0)),
            Order::Close { app } => self.close(&app),
            Order::End { app } => self.end(&app),
        }
    }

    fn send(&self, message: Msg) -> Result<(), &'static str> {
        self.poster.send(message);
        Ok(())
    }

    fn close(&self, id: &str) -> Result<(), &'static str> {
        let windows = cc_wins::main_windows();
        // Only what the page could have shown.
        let app = find(self.apps(&processes::list(), &windows), id)?;
        for (window, exe) in &windows {
            if exe.as_os_str().eq_ignore_ascii_case(&app.id) {
                cc_wins::close(*window);
            }
        }
        Ok(())
    }

    fn end(&self, id: &str) -> Result<(), &'static str> {
        let procs = processes::list();
        let app = find(self.apps(&procs, &cc_wins::main_windows()), id)?;
        let mut refused = 0;
        for process in apps::members(&procs, &app) {
            // Many are gone as soon as the first one is.
            if let Err(e) = processes::end(process)
                && processes::list().iter().any(|p| (p.pid, p.started) == (process.pid, process.started))
            {
                log!("ending {}: {e}", process.name);
                refused += 1;
            }
        }
        if refused == 0 { Ok(()) } else { Err("Windows did not let it be ended. It may run as administrator.") }
    }
}

fn find(apps: Vec<App>, id: &str) -> Result<App, &'static str> {
    apps.into_iter().find(|a| a.id == id).ok_or("It is not running any more.")
}

fn name(exe: &Path) -> String {
    let short = |name: String| name.chars().take(60).collect();
    let stem = || exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    short(processes::description(exe).unwrap_or_else(stem))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_orders() {
        let order = |text: &str| serde_json::from_str::<Order>(text).ok();
        assert_eq!(order(r#"{"do": "screens-off"}"#), Some(Order::ScreensOff));
        assert_eq!(order(r#"{"do": "volume", "to": 40}"#), Some(Order::Volume { to: 40 }));
        assert_eq!(order(r#"{"do": "close", "app": "C:\\a.exe"}"#), Some(Order::Close { app: r"C:\a.exe".into() }));
        for wrong in ["", "{}", r#"{"do": "format"}"#, r#"{"do": "volume", "to": -1}"#, r#"{"do": "end"}"#] {
            assert_eq!(order(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn programs_have_names() {
        assert_eq!(name(Path::new(r"C:\no such folder\thing.exe")), "thing");
    }
}
