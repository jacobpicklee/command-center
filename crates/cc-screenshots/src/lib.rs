//! Screenshots: PrtSc for every monitor, Ctrl+PrtSc for an area, Alt+PrtSc for the active window. Each goes to the
//! clipboard and into the user's Screenshots folder.
//!
//! Copying, encoding and saving happen on workers. Between two screenshots nothing is kept.

mod capture;
mod pick;
mod picker;
mod pixels;
mod save;
#[doc(hidden)]
pub mod view;

#[doc(hidden)]
pub use pixels::{show, thumb};

use capture::{Shot, frame};
use cc_core::{
    Action, Bitmap, Button, Capture, Ctx, Event, Image, Input, Kind, Module, Monitor, PxRect, Result, Surface, System,
    at_cursor, log, monitors,
};
use picker::{Frozen, Outcome, Picker, cut};
use std::path::PathBuf;
use std::time::Duration;
use view::{NOTE_H, NOTE_W, Note, THUMB_H, THUMB_W};
use windows::Win32::Foundation::{HWND, POINT};
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

/// Timer: the confirmation has been there long enough.
const GONE: u32 = 1;
const STAYS: Duration = Duration::from_secs(4);
/// From the edges of the free space, in logical pixels.
const GAP: f32 = 12.0;
/// Every monitor in one picture is about 40 MB, so more than this at a time are refused.
const AT_ONCE: u32 = 3;

/// Where pictures go. Examples use a folder of their own and leave the clipboard alone.
#[doc(hidden)]
#[derive(Clone, Copy)]
pub struct Places {
    pub folder: fn() -> Result<PathBuf>,
    pub clipboard: bool,
}

enum Msg {
    Frozen(Result<Frozen>),
    Saved(Saved),
}

/// What became of one picture.
struct Saved {
    file: std::result::Result<PathBuf, String>,
    copied: bool,
    size: (i32, i32),
    thumb: Option<Image>,
}

struct Confirmation {
    surface: Surface,
    view: Note,
    file: Option<PathBuf>,
}

struct Screenshots {
    ctx: Ctx,
    places: Places,
    /// A worker is copying the screen for the picker.
    freezing: bool,
    picker: Option<Picker>,
    saving: u32,
    note: Option<Confirmation>,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    load_with(ctx, Places { folder: save::screenshots_folder, clipboard: true })
}

#[doc(hidden)]
pub fn load_with(ctx: &Ctx, places: Places) -> Result<Box<dyn Module>> {
    Ok(Box::new(Screenshots { ctx: ctx.clone(), places, freezing: false, picker: None, saving: 0, note: None }))
}

impl Module for Screenshots {
    fn event(&mut self, event: Event) {
        match event {
            Event::Surface(id, input) => {
                if self.picker.as_ref().is_some_and(|p| p.owns(id)) {
                    self.pick(id, &input);
                } else if self.note.as_ref().is_some_and(|n| n.surface.id() == id) {
                    self.note_input(&input);
                }
            }
            Event::Message(m) => match m.downcast::<Msg>().map(|m| *m) {
                Ok(Msg::Frozen(frozen)) => self.frozen(frozen),
                Ok(Msg::Saved(saved)) => self.saved(saved),
                Err(_) => {}
            },
            Event::Timer(GONE) => {
                self.close_note();
            }
            Event::System(System::DisplayChanged) => {
                self.picker = None;
                self.close_note();
            }
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        let Action::Capture(what) = action else { return false };
        // The frozen screen is for picking, not for more pictures.
        if self.picker.is_some() || self.freezing {
            return true;
        }
        if self.saving >= AT_ONCE {
            log!("still busy with {AT_ONCE} screenshots, so this one was not taken");
            return true;
        }
        // Not our own confirmation of the last one.
        let hidden = self.close_note();
        match what {
            Capture::All => self.take(hidden, |monitors| pixels::around(monitors.iter().map(|m| m.rect))),
            Capture::Window => {
                let window = unsafe { GetForegroundWindow() };
                // Without one, the monitor the user looks at.
                let area = frame(window).or_else(|| at_cursor().map(|m| m.rect));
                self.take(hidden, move |monitors| {
                    let all = pixels::around(monitors.iter().map(|m| m.rect))?;
                    area.and_then(|a| pixels::overlap(a, all))
                });
            }
            Capture::Region => {
                self.freezing = true;
                self.ctx.worker(move || {
                    settle(hidden);
                    Msg::Frozen(freeze())
                });
            }
        }
        true
    }
}

/// Waits until windows that were just closed are off the screen.
fn settle(hidden: bool) {
    if hidden {
        let _ = unsafe { DwmFlush() };
    }
}

fn freeze() -> Result<Frozen> {
    let mut pointer = POINT::default();
    let _ = unsafe { GetCursorPos(&mut pointer) };
    let all = monitors();
    let screens = all.iter().map(|m| Ok((*m, capture::capture(m.rect, &all)?))).collect::<Result<Vec<_>>>()?;
    Ok(Frozen { screens, windows: capture::windows(), pointer: (pointer.x, pointer.y) })
}

impl Screenshots {
    fn take(&mut self, hidden: bool, area: impl FnOnce(&[Monitor]) -> Option<PxRect> + Send + 'static) {
        self.save(move || {
            settle(hidden);
            let monitors = monitors();
            capture::capture(area(&monitors).ok_or_else(windows::core::Error::empty)?, &monitors)
        });
    }

    /// Gets a picture and stores it, all on a worker.
    fn save(&mut self, picture: impl FnOnce() -> Result<Shot> + Send + 'static) {
        self.saving += 1;
        let (places, owner) = (self.places, self.ctx.main_window().0 as isize);
        let scale = at_cursor().map_or(1.0, |m| m.scale);
        self.ctx.worker(move || {
            // Every way out reports, or the count of what is under way would never go down.
            let saved = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| store(picture, places, owner, scale)));
            Msg::Saved(saved.unwrap_or_else(|_| failed("something went wrong".into())))
        });
    }

    fn frozen(&mut self, frozen: Result<Frozen>) {
        self.freezing = false;
        match frozen.and_then(|f| Picker::open(&self.ctx, f)) {
            Ok(picker) => self.picker = Some(picker),
            Err(e) => {
                log!("no frozen screen: {e}");
                self.confirm(failed(e.message()));
            }
        }
    }

    fn pick(&mut self, surface: cc_core::SurfaceId, input: &Input) {
        let Some(picker) = &mut self.picker else { return };
        match picker.input(&self.ctx, surface, input) {
            Outcome::Stay => {}
            Outcome::Cancel => self.picker = None,
            Outcome::Picked(area) => {
                if let Some(picker) = self.picker.take() {
                    let shots = picker.into_shots();
                    self.save(move || cut(shots, area));
                }
            }
        }
    }

    fn saved(&mut self, saved: Saved) {
        self.saving = self.saving.saturating_sub(1);
        // It would be part of the frozen screen, or lie on top of it.
        if self.picker.is_none() && !self.freezing {
            self.confirm(saved);
        }
    }

    fn confirm(&mut self, saved: Saved) {
        self.note = None;
        let Some(monitor) = at_cursor() else { return };
        let px = |v: f32| (v * monitor.scale).round() as i32;
        let (w, h, gap, work) = (px(NOTE_W), px(NOTE_H), px(GAP), monitor.work);
        let rect = PxRect::new(work.right() - w - gap, work.bottom() - h - gap, w, h);
        let thumb = saved.thumb.and_then(|i| {
            let (w, h) = (i.w as f32 / monitor.scale, i.h as f32 / monitor.scale);
            Some((Bitmap::new(&i).ok()?, w, h))
        });
        let size = view::size(saved.size.0, saved.size.1);
        let (title, detail, failed) = match (&saved.file, saved.copied) {
            (Ok(_), true) => ("Screenshot saved", format!("{size}, also copied"), false),
            (Ok(_), false) => ("Screenshot saved", format!("{size}, but not copied"), false),
            (Err(why), true) => ("Only on the clipboard", format!("Not saved: {why}"), true),
            (Err(why), false) => ("No screenshot", why.clone(), true),
        };
        match self.ctx.surface(Kind::Bar, rect, &monitor) {
            Ok(surface) => {
                let view = Note { thumb, title: title.into(), detail, failed };
                let mut note = Confirmation { surface, view, file: saved.file.ok() };
                note.draw();
                self.note = Some(note);
                self.ctx.once(GONE, STAYS);
            }
            Err(e) => log!("no confirmation: {e}"),
        }
    }

    fn note_input(&mut self, input: &Input) {
        let Some(note) = &mut self.note else { return };
        match input {
            Input::Hover(over) => {
                note.draw();
                // Stays while the user looks at it.
                if over.is_some() {
                    self.ctx.cancel(GONE);
                } else {
                    self.ctx.once(GONE, STAYS);
                }
            }
            Input::Click { button, .. } => {
                if let (Button::Left, Some(file)) = (button, note.file.take())
                    && let Err(e) = cc_apps::show_in_folder(&file)
                {
                    log!("the screenshot's folder does not open: {e}");
                }
                self.close_note();
            }
            _ => {}
        }
    }

    /// True if there was one.
    fn close_note(&mut self) -> bool {
        self.ctx.cancel(GONE);
        self.note.take().is_some()
    }
}

impl Confirmation {
    fn draw(&mut self) {
        let view = &self.view;
        self.surface.draw(|c| view::note(view, c));
    }
}

fn failed(why: String) -> Saved {
    Saved { file: Err(why), copied: false, size: (0, 0), thumb: None }
}

/// Runs on a worker.
fn store(picture: impl FnOnce() -> Result<Shot>, places: Places, owner: isize, scale: f32) -> Saved {
    let time = unsafe { GetLocalTime() };
    let Shot { dib, .. } = match picture() {
        Ok(shot) => shot,
        Err(e) => {
            log!("no screenshot: {e}");
            return failed(e.message());
        }
    };
    let px = |v: f32| (v * scale).round() as i32;
    let thumb = pixels::thumb(dib.bytes(), dib.w, dib.h, px(THUMB_W), px(THUMB_H));
    // First, as the user may be about to paste.
    let copied = places.clipboard
        && save::clipboard(&dib, HWND(owner as *mut _))
            .inspect_err(|e| log!("the screenshot is not on the clipboard: {e}"))
            .is_ok();
    let file = (places.folder)().and_then(|folder| save::file(&dib, &folder, &time));
    let file = file.map_err(|e| {
        log!("the screenshot was not saved: {e}");
        e.message()
    });
    Saved { file, copied, size: (dib.w, dib.h), thumb }
}
