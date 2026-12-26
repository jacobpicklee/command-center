//! The clipboard history on Win+V: find something copied earlier and paste it.
//!
//! The history is Windows' own. This only shows it, so what programs keep out of it stays out, and with the panel
//! closed nothing is kept but the claim on the keys.

mod history;
mod list;
mod paste;

// Public only for `examples/shots.rs`.
#[doc(hidden)]
pub mod view;
#[doc(hidden)]
pub use list::VISIBLE;

use cc_core::{
    Action, Bitmap, Button, Ctx, Event, Id, Input, Kind, Module, Monitor, PxRect, Result, Surface, System, TextField,
    at_cursor, log, primary,
};
use cc_shell::keys::{self, Claim, Combo};
use history::{Entry, History, News, Number};
use list::List;
use paste::{Next, Target, Waiting};
use std::collections::HashMap;
use std::time::{Duration, SystemTime};
use view::{PICTURE_H, PICTURE_W, ROWS, Row, View, What};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;

/// Timers: the history did not answer, and the next look while pasting.
const SLOW: u32 = 1;
const PASTE: u32 = 2;

const ESCAPE: u16 = 0x1B;
const ENTER: u16 = 0x0D;
const TAB: u16 = 0x09;
const UP: u16 = 0x26;
const DOWN: u16 = 0x28;
const DELETE: u16 = 0x2E;

enum Msg {
    WinV,
    /// From the history with this number.
    News(u32, News),
}

/// The history is being read, and the panel opens when it is there.
struct Opening {
    history: History,
    target: Target,
}

struct Panel {
    surface: Surface,
    monitor: Monitor,
    history: History,
    target: Target,
    field: TextField,
    list: List,
    /// `None` while it is being decoded. At most as many as the history has entries.
    pictures: HashMap<Number, Option<(Bitmap, f32, f32)>>,
    /// Where the pointer was last seen, to tell a moved mouse from a panel appearing under it.
    pointer: (i32, i32),
    /// Parts of a wheel notch not used yet.
    wheel: f32,
    /// An entry was chosen, so nothing else counts any more.
    chosen: bool,
}

struct Clipboard {
    /// First, so it is dropped first: Win+V is Windows' again before anything else goes.
    _claim: Claim,
    ctx: Ctx,
    opening: Option<Opening>,
    panel: Option<Panel>,
    pasting: Option<(Waiting, Target)>,
    /// Counts histories, so that late news is recognised.
    number: u32,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let claim = keys::claim(&[Combo::WinV], ctx.poster().callback(|_| Msg::WinV))?;
    Ok(Box::new(Clipboard { _claim: claim, ctx: ctx.clone(), opening: None, panel: None, pasting: None, number: 0 }))
}

impl Module for Clipboard {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => match m.downcast::<Msg>().map(|m| *m) {
                Ok(Msg::WinV) => self.toggle(),
                Ok(Msg::News(number, news)) if number == self.number => self.news(news),
                _ => {}
            },
            Event::Surface(id, input) => {
                if self.panel.as_ref().is_some_and(|p| p.surface.id() == id) {
                    self.input(input);
                }
            }
            Event::Timer(SLOW) => {
                log!("the clipboard history does not answer");
                self.leave_to_windows();
            }
            Event::Timer(PASTE) => self.paste(),
            Event::System(System::DisplayChanged) => self.close(),
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        if action != Action::Clipboard {
            return false;
        }
        self.toggle();
        true
    }
}

impl Clipboard {
    fn toggle(&mut self) {
        if self.panel.is_some() {
            return self.close();
        }
        if self.opening.is_some() || self.pasting.is_some() {
            return;
        }
        self.number += 1;
        let (poster, number) = (self.ctx.poster(), self.number);
        match History::open(move |news| poster.send(Msg::News(number, news))) {
            Ok(history) => {
                self.opening = Some(Opening { history, target: Target::now() });
                self.ctx.once(SLOW, Duration::from_millis(1_000));
            }
            Err(e) => {
                log!("no clipboard history: {e}");
                self.leave_to_windows();
            }
        }
    }

    /// Win+V as if we were not there. Windows also explains how to turn the history on.
    fn leave_to_windows(&mut self) {
        self.close();
        keys::send_native(Combo::WinV);
    }

    /// Frees everything the panel holds.
    fn close(&mut self) {
        self.ctx.cancel(SLOW);
        self.ctx.cancel(PASTE);
        (self.opening, self.panel, self.pasting) = (None, None, None);
    }

    fn news(&mut self, news: News) {
        match news {
            News::Unavailable => self.leave_to_windows(),
            News::Entries(entries) => {
                self.ctx.cancel(SLOW);
                if let Some(opening) = self.opening.take() {
                    self.open(opening, entries);
                }
            }
            News::Picture(number, image) => {
                if let Some(p) = &mut self.panel {
                    let size = (image.w as f32 / p.monitor.scale, image.h as f32 / p.monitor.scale);
                    p.pictures.insert(number, Bitmap::new(&image).ok().map(|b| (b, size.0, size.1)));
                    self.draw();
                }
            }
            News::Deleted(number) => {
                if let Some(p) = &mut self.panel {
                    p.list.remove(number);
                    p.pictures.remove(&number);
                    self.draw();
                }
            }
            News::Copied(true) => {
                if let Some(p) = &self.panel {
                    self.pasting = Some((Waiting::default(), p.target));
                    self.ctx.timer(PASTE, Duration::from_millis(15));
                }
            }
            News::Copied(false) => self.close(),
        }
    }

    fn open(&mut self, opening: Opening, entries: Vec<Entry>) {
        let Some(monitor) = at_cursor().or_else(primary) else { return };
        let rect = place(&monitor, view::height(&View::default()));
        let surface = match self.ctx.surface(Kind::Panel, rect, &monitor) {
            Ok(surface) => surface,
            Err(e) => return log!("clipboard: {e}"),
        };
        self.panel = Some(Panel {
            surface,
            monitor,
            history: opening.history,
            target: opening.target,
            field: TextField::default(),
            list: List::new(entries),
            pictures: HashMap::new(),
            pointer: pointer(),
            wheel: 0.0,
            chosen: false,
        });
        self.draw();
    }

    fn draw(&mut self) {
        let Some(p) = &mut self.panel else { return };
        let longest = (PICTURE_W * p.monitor.scale).round();
        let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let mut rows = Vec::new();
        for entry in p.list.visible() {
            let what = match &entry.kind {
                history::Kind::Text(text) => What::Text(view::flat(text)),
                history::Kind::Other => What::Other,
                history::Kind::Picture => What::Picture(match p.pictures.get(&entry.number) {
                    Some(picture) => picture.clone().map(|(b, w, h)| fit(b, w, h)),
                    None => {
                        p.history.picture(entry.number, longest as u32);
                        p.pictures.insert(entry.number, None);
                        None
                    }
                }),
            };
            rows.push(Row { what, age: view::age(now - entry.time) });
        }
        let view = View {
            field: p.field.clone(),
            rows,
            selected: p.list.selected_row(),
            status: match () {
                () if p.list.is_empty() => Some("Nothing has been copied yet"),
                () if p.list.count() == 0 => Some("Nothing found"),
                () => None,
            },
            scrolled: (p.list.scroll(), p.list.count()),
        };
        p.surface.set_rect(place(&p.monitor, view::height(&view)));
        p.surface.draw(|c| view::paint(&view, c));
    }

    fn input(&mut self, input: Input) {
        let Some(p) = &mut self.panel else { return };
        match input {
            Input::Blur | Input::Key { vk: ESCAPE, .. } => return self.close(),
            _ if p.chosen => return,
            Input::Key { vk: ENTER, .. } => {
                let selected = p.list.selected();
                return self.choose(selected);
            }
            Input::Click { id, button: Button::Left, .. } => {
                let number = row_of(id).and_then(|row| p.list.row(row));
                return self.choose(number);
            }
            Input::Key { vk: DELETE, .. } => {
                if let Some(number) = p.list.selected() {
                    p.history.delete(number);
                }
                return;
            }
            Input::Key { vk: DOWN, .. } | Input::Key { vk: TAB, shift: false, ctrl: false, .. } => p.list.step(true),
            Input::Key { vk: UP, .. } | Input::Key { vk: TAB, shift: true, ctrl: false, .. } => p.list.step(false),
            Input::Key { .. } | Input::Char(_) => {
                let before = p.field.text();
                if !p.field.input(&input) {
                    return;
                }
                let text = p.field.text();
                if text != before {
                    p.list.filter(&text);
                }
            }
            Input::Hover(id) => {
                let now = pointer();
                // The panel appearing or scrolling under a resting mouse chooses nothing.
                if now == p.pointer {
                    return;
                }
                p.pointer = now;
                let Some(row) = id.and_then(row_of) else { return };
                p.list.select_row(row);
            }
            Input::Wheel { delta, .. } => {
                p.wheel += delta;
                let notches = p.wheel.trunc();
                p.wheel -= notches;
                if notches == 0.0 {
                    return;
                }
                p.list.scroll_by(-notches as i32);
            }
            _ => return,
        }
        self.draw();
    }

    fn choose(&mut self, number: Option<Number>) {
        if let (Some(p), Some(number)) = (&mut self.panel, number) {
            p.chosen = true;
            p.history.copy(number);
        }
    }

    /// Runs on a short timer from the choice until the keys are pressed.
    fn paste(&mut self) {
        let Some((waiting, target)) = &mut self.pasting else { return self.ctx.cancel(PASTE) };
        let target = *target;
        match waiting.check(target.look()) {
            Next::Wait => {}
            Next::Close => {
                // While we are still in front and may decide who comes next.
                target.bring_back();
                self.panel = None;
            }
            Next::Press => {
                self.close();
                paste::press();
            }
            Next::GiveUp => {
                log!("not pasted, as the program from before did not get the keyboard back");
                self.close();
            }
        }
    }
}

/// Decoding limits the longer side only, so a tall picture is still too tall.
fn fit(bitmap: Bitmap, w: f32, h: f32) -> (Bitmap, f32, f32) {
    let scale = (PICTURE_W / w).min(PICTURE_H / h).min(1.0);
    (bitmap, (w * scale).max(1.0), (h * scale).max(1.0))
}

fn row_of(id: Id) -> Option<usize> {
    id.checked_sub(ROWS).map(|r| r as usize).filter(|&r| r < VISIBLE)
}

fn pointer() -> (i32, i32) {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    (at.x, at.y)
}

/// Centred, a quarter of the way down.
fn place(monitor: &Monitor, height: f32) -> PxRect {
    let (w, h) = ((view::WIDTH * monitor.scale).round() as i32, (height * monitor.scale).round() as i32);
    PxRect::new(monitor.rect.x + (monitor.rect.w - w) / 2, monitor.rect.y + monitor.rect.h / 4, w, h)
}
