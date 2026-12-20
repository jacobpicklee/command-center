//! Receives the notification-area icons of other programs, without injecting anything.
//!
//! `Shell_NotifyIcon` sends its data to the first window of class `Shell_TrayWnd`. A hidden window of ours
//! stands above Explorer's, reads each message and passes it on, so Explorer's own tray stays correct and
//! simply takes over again when ours goes away.

mod app_bar;
mod click;
mod explorer;
mod host;
mod icons;
mod message;
mod owner;

use cc_base::{Callback, Image};
use click::Target;
use std::sync::{Mutex, mpsc};
use std::thread::JoinHandle;
use windows::Win32::Foundation::{E_FAIL, LPARAM, POINT, WPARAM};
use windows::Win32::UI::Shell::{NIN_POPUPCLOSE, NIN_POPUPOPEN};
use windows::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, PostThreadMessageW, WM_MOUSEMOVE, WM_QUIT};
use windows::core::Result;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayIcon {
    /// Stays the same while the icon exists, also if its app deletes it and adds it again.
    pub key: u64,
    /// File name of the owner in lower case, such as `discord.exe`. Empty if it could not be read.
    pub exe: String,
    pub tip: String,
    pub image: Image,
    /// Callback format the app asked for: 0, 3 or 4. Only for diagnosis.
    pub version: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
    /// The second press of a double-click. Send `Left` for the first.
    DoubleLeft,
}

/// Holds the place in front of Explorer's tray. Dropping it gives the tray back.
pub struct Tray {
    icons: host::Shared,
    /// The icon whose app was told that the pointer rests on it.
    hovered: Mutex<Option<Hovered>>,
    thread: Option<JoinHandle<()>>,
    thread_id: u32,
}

struct Hovered {
    key: u64,
    target: Target,
    at: POINT,
}

impl Tray {
    /// Icons arrive one by one over the next moments. Fails if this process already has a `Tray`.
    pub fn start(on_change: Callback<()>) -> Result<Tray> {
        let icons = host::Shared::default();
        let (ready, started) = mpsc::channel();
        let shared = icons.clone();
        let thread =
            std::thread::Builder::new().name("tray".into()).spawn(move || host::run(shared, on_change, ready))?;
        let thread_id = started.recv().unwrap_or_else(|_| Err(E_FAIL.into()))?;
        Ok(Tray { icons, hovered: Mutex::default(), thread: Some(thread), thread_id })
    }

    /// The visible icons, oldest first.
    pub fn icons(&self) -> Vec<TrayIcon> {
        host::lock(&self.icons).visible(owner::alive)
    }

    /// Call this while handling the user's click: only then may we pass the right to the foreground on to the
    /// app, which needs it to open a menu that closes properly. `at` is in physical screen coordinates.
    pub fn click(&self, key: u64, b: Button, at: POINT) {
        self.leave();
        let Some(target) = self.target(key, at) else { return };
        let _ = unsafe { AllowSetForegroundWindow(target.pid) };
        for &event in click::events(target.version, b) {
            target.send(event, at);
        }
    }

    /// The pointer rests on an icon, or moved on it. Version 4 apps may show their own popup.
    pub fn hover(&self, key: u64, at: POINT) {
        let Some(target) = self.target(key, at) else { return };
        let before = self.set_hovered(Some(Hovered { key, target, at }));
        target.send(WM_MOUSEMOVE, at);
        if before.as_ref().map(|h| h.key) != Some(key) {
            close_popup(before);
            if target.version >= 4 {
                target.send(NIN_POPUPOPEN, at);
            }
        }
    }

    /// The pointer left the icon from the last `hover`, so its popup should close.
    pub fn leave(&self) {
        close_popup(self.set_hovered(None));
    }

    fn set_hovered(&self, now: Option<Hovered>) -> Option<Hovered> {
        std::mem::replace(&mut *self.hovered.lock().unwrap_or_else(|e| e.into_inner()), now)
    }

    /// Also remembers where the icon is, for apps that ask.
    fn target(&self, key: u64, at: POINT) -> Option<Target> {
        let mut icons = host::lock(&self.icons);
        let icon = icons.get_mut(key).filter(|i| owner::alive(i))?;
        icon.at = Some(at);
        Some((&*icon).into())
    }
}

fn close_popup(hovered: Option<Hovered>) {
    if let Some(h) = hovered
        && h.target.version >= 4
    {
        h.target.send(NIN_POPUPCLOSE, h.at);
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let _ = unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0)) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
