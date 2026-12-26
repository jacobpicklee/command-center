//! Alt+Tab: the open windows with live previews.
//!
//! The panel never takes the keyboard. All keys come from the hook in `cc-shell` while Alt is held, and the focus
//! changes only once, to the chosen window. Closed, this keeps the order of the windows and their small icons.

mod icons;
mod list;
mod preview;
mod typing;

// Public only for `examples/shots.rs`.
#[doc(hidden)]
pub mod layout;
#[doc(hidden)]
pub mod view;

use cc_apps::{App, Catalog};
use cc_core::{
    Button, Ctx, Event, Id, Input, Kind, Module, Monitor, PxRect, Rect, Result, Surface, System, TextField, at_cursor,
    fullscreen_in_front, log, primary,
};
use cc_shell::keys::{self, Claim, Press, Switch, Switching};
use cc_wins::{Tracker, Win};
use icons::{Icons, Job, Loaded};
use layout::{Layout, Room};
use list::{Entry, IconKey, List, short_title};
use preview::Preview;
use std::collections::HashMap;
use std::time::Duration;
use view::{CLOSE, LARGE, SMALL, TILE, Tile, View};

/// Timer.
const SHOW: u32 = 1;
/// Letting go of Alt sooner switches without showing the panel.
const SHOW_AFTER: Duration = Duration::from_millis(150);

const BACKSPACE: u16 = 0x08;
const TAB: u16 = 0x09;
const ENTER: u16 = 0x0D;
const LEFT: u16 = 0x25;
const UP: u16 = 0x26;
const RIGHT: u16 = 0x27;
const DOWN: u16 = 0x28;
const DELETE: u16 = 0x2E;

/// The shape of a tile whose window has no preview.
const PLAIN: f32 = 1.5;

enum Msg {
    Switching(Switching),
    Windows,
    Apps,
    Icons(Loaded),
}

/// From Alt+Tab until Alt goes up.
struct Session {
    number: u32,
    list: List,
    field: TextField,
    /// Not in a quick Alt+Tab.
    panel: Option<Panel>,
}

/// Fields are dropped from top to bottom, and the previews have to go before the window they are on.
struct Panel {
    previews: HashMap<isize, Preview>,
    surface: Surface,
    monitor: Monitor,
    layout: Layout,
    /// In place of previews.
    large: Icons,
    pointed: Option<usize>,
}

struct Switcher {
    /// First, so it is dropped first: Alt+Tab is Windows' again before anything else goes.
    _claim: Claim,
    session: Option<Session>,
    tracker: Tracker,
    catalog: Catalog,
    icons: Icons,
    ctx: Ctx,
    only: fn(&Win) -> bool,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    load_with(ctx, |_| true)
}

/// `load` with some of the windows, for examples that must not touch the others.
#[doc(hidden)]
pub fn load_with(ctx: &Ctx, only: fn(&Win) -> bool) -> Result<Box<dyn Module>> {
    let poster = ctx.poster();
    let tracker = Tracker::start(poster.callback(|()| Msg::Windows))?;
    let catalog = Catalog::start(poster.callback(|()| Msg::Apps))?;
    let claim = keys::claim_switching(fullscreen_in_front, poster.callback(Msg::Switching))?;
    let icons = Icons::default();
    Ok(Box::new(Switcher { _claim: claim, session: None, tracker, catalog, icons, ctx: ctx.clone(), only }))
}

impl Module for Switcher {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => match m.downcast::<Msg>().map(|m| *m) {
                Ok(Msg::Switching(news)) => self.switching(news),
                Ok(Msg::Windows | Msg::Apps) => self.refresh(),
                Ok(Msg::Icons(loaded)) => {
                    let large = self.session.as_mut().and_then(|s| s.panel.as_mut()).map(|p| &mut p.large);
                    let used = self.icons.add(&loaded) | large.is_some_and(|l| l.add(&loaded));
                    if used {
                        self.draw();
                    }
                }
                Err(_) => {}
            },
            Event::Timer(SHOW) => self.show(),
            Event::Surface(id, input) => {
                let panel = self.session.as_ref().and_then(|s| s.panel.as_ref());
                if panel.is_some_and(|p| p.surface.id() == id) {
                    self.pointer(input);
                }
            }
            Event::System(System::DisplayChanged) => self.give_up(),
            _ => {}
        }
    }
}

impl Switcher {
    fn switching(&mut self, news: Switching) {
        if let Switch::Begin { back } = news.what {
            return self.begin(news.session, back);
        }
        // Late news of a session that has ended here.
        if self.session.as_ref().is_none_or(|s| s.number != news.session) {
            return;
        }
        match news.what {
            Switch::Key(press) => self.key(press),
            Switch::Commit => self.switch(),
            Switch::Cancel | Switch::Begin { .. } => self.close(),
        }
    }

    fn begin(&mut self, number: u32, back: bool) {
        self.close();
        let all = self.windows().iter().map(|(win, app)| entry(win, app.as_ref())).collect();
        let list = List::new(all, self.tracker.in_front(), back);
        self.session = Some(Session { number, list, field: TextField::default(), panel: None });
        self.ctx.once(SHOW, SHOW_AFTER);
    }

    fn windows(&self) -> Vec<(Win, Option<App>)> {
        let listed = self.tracker.recent().into_iter().filter(self.only);
        listed.map(|w| (self.catalog.for_window(&w.exe, w.aumid.as_deref()), w)).map(|(app, w)| (w, app)).collect()
    }

    /// Frees everything the panel holds.
    fn close(&mut self) {
        self.ctx.cancel(SHOW);
        self.session = None;
    }

    /// Alt may still be held, so the keys have to go back to Windows.
    fn give_up(&mut self) {
        if let Some(session) = &self.session {
            keys::end_switching(session.number);
        }
        self.close();
    }

    /// To the selected window.
    fn switch(&mut self) {
        let window = self.session.as_ref().and_then(|s| s.list.get(s.list.selected())).map(|e| e.hwnd);
        self.give_up();
        if let Some(window) = window {
            cc_wins::activate(window);
        }
    }

    fn key(&mut self, press: Press) {
        let Some(s) = &mut self.session else { return };
        // The keys choose now, until the mouse moves again.
        if let Some(p) = &mut s.panel {
            p.surface.await_pointer();
            p.pointed = None;
        }
        let fresh = !press.repeat;
        match press.vk {
            TAB => s.list.step(!press.shift, fresh),
            RIGHT | LEFT => s.list.step(press.vk == RIGHT, fresh),
            UP | DOWN => {
                self.show();
                self.step_row(press.vk == DOWN);
            }
            ENTER if fresh => return self.switch(),
            DELETE if fresh => {
                self.show();
                return self.close_window(None);
            }
            ENTER | DELETE => return,
            // Also on the number pad.
            0x31..=0x39 | 0x61..=0x69 if !press.shift && !press.ctrl => {
                if fresh && s.list.select(usize::from(press.vk & 0xF) - 1) {
                    self.switch();
                }
                return;
            }
            _ => return self.typed(&press),
        }
        // A quick Alt+Tab+Tab needs no panel either.
        self.draw();
    }

    fn step_row(&mut self, down: bool) {
        let Some(s) = &mut self.session else { return };
        let next = s.panel.as_ref().and_then(|p| p.layout.next_row(s.list.selected(), down));
        if let Some(next) = next {
            s.list.select(next);
        }
    }

    fn typed(&mut self, press: &Press) {
        let Some(s) = &mut self.session else { return };
        let input = match typing::letter(press) {
            Some(' ') if s.field.is_empty() => return,
            Some(letter) => Input::Char(letter),
            None if press.vk == BACKSPACE => Input::Key { vk: BACKSPACE, ctrl: press.ctrl, shift: false, alt: false },
            None => return,
        };
        let before = s.field.text();
        s.field.input(&input);
        let text = s.field.text();
        if text != before {
            s.list.filter(&text);
        }
        self.show();
        self.draw();
    }

    /// Asks the window in this place to close, or the selected one. It goes from the panel when it is really gone.
    fn close_window(&mut self, place: Option<usize>) {
        if let Some(s) = &self.session
            && let Some(entry) = s.list.get(place.unwrap_or(s.list.selected()))
        {
            cc_wins::close(entry.hwnd);
        }
    }

    fn pointer(&mut self, input: Input) {
        let Some(s) = &mut self.session else { return };
        let Some(p) = &mut s.panel else { return };
        match input {
            Input::Hover(id) => {
                p.pointed = id.and_then(place_of);
                if let Some(place) = p.pointed {
                    s.list.select(place);
                }
                self.draw();
            }
            Input::Click { id, button: Button::Left, .. } => {
                let Some(place) = place_of(id) else { return };
                if id >= CLOSE {
                    self.close_window(Some(place));
                } else if s.list.select(place) {
                    self.switch();
                }
            }
            _ => {}
        }
    }

    /// The windows or the apps changed.
    fn refresh(&mut self) {
        if self.session.is_none() {
            return;
        }
        let all = self.windows().iter().map(|(win, app)| entry(win, app.as_ref())).collect();
        if let Some(s) = &mut self.session {
            s.list.update(all);
            if let Some(p) = &mut s.panel {
                p.previews.retain(|w, _| s.list.all().iter().any(|e| e.hwnd == *w));
            }
        }
        self.draw();
    }

    /// Opens the panel if it is not open yet.
    fn show(&mut self) {
        self.ctx.cancel(SHOW);
        let Some(s) = &mut self.session else { return };
        if s.panel.is_some() {
            return;
        }
        let Some(monitor) = at_cursor().or_else(primary) else { return };
        // It gets its real place when its size is known.
        let rect = PxRect::new(monitor.rect.x, monitor.rect.y, 1, 1);
        let surface = match self.ctx.surface(Kind::Bar, rect, &monitor) {
            Ok(surface) => surface,
            // Letting go of Alt still switches.
            Err(e) => return log!("no panel: {e}"),
        };
        let px = |size: f32| (size * monitor.scale).round() as u32;
        if self.icons.px != px(SMALL) {
            self.icons = Icons::new(px(SMALL));
        }
        self.icons.keep(|key| s.list.all().iter().any(|e| e.icon == *key));
        surface.await_pointer();
        s.panel = Some(Panel {
            previews: HashMap::new(),
            surface,
            monitor,
            layout: Layout::default(),
            large: Icons::new(px(LARGE)),
            pointed: None,
        });
        self.draw();
    }

    fn draw(&mut self) {
        let Some(s) = &mut self.session else { return };
        let Some(p) = &mut s.panel else { return };
        let scale = p.monitor.scale;
        let mut sizes = HashMap::new();
        for e in s.list.all() {
            let preview = p.previews.entry(e.hwnd).or_insert_with(|| Preview::new(p.surface.hwnd(), e.hwnd));
            if let Some((w, h)) = preview.size() {
                sizes.insert(e.hwnd, (w / scale, h / scale));
            }
        }
        let aspect = |e: &Entry| sizes.get(&e.hwnd).map_or(PLAIN, |(w, h)| w / h);
        let room = Room::on((p.monitor.work.w as f32 / scale, p.monitor.work.h as f32 / scale));
        // From all windows, so that nothing changes its size while somebody types.
        let height = layout::preview_height(&s.list.all().iter().map(aspect).collect::<Vec<_>>(), room);
        let aspects: Vec<f32> = s.list.found().map(|(e, _)| aspect(e)).collect();
        let typed = !s.field.is_empty();
        p.layout = Layout::new(&aspects, height, typed, room, s.list.selected(), p.layout.first);

        let (mut small, mut large) = (Vec::new(), Vec::new());
        let mut tiles = Vec::new();
        for (e, hits) in s.list.found() {
            if self.icons.wants(&e.icon) {
                small.push((e.icon.clone(), e.hwnd));
            }
            let instead = (!sizes.contains_key(&e.hwnd)).then(|| {
                if p.large.wants(&e.icon) {
                    large.push((e.icon.clone(), e.hwnd));
                }
                p.large.get(&e.icon)
            });
            tiles.push(Tile { icon: self.icons.get(&e.icon), title: e.title.clone(), hits: hits.to_vec(), instead });
        }
        let view = View {
            field: typed.then(|| s.field.clone()),
            tiles,
            selected: s.list.selected(),
            pointed: p.pointed,
            layout: p.layout.clone(),
        };
        p.surface.set_rect(centred(&p.monitor, view.layout.size));
        p.surface.draw(|c| view::paint(&view, c));

        let mut places = HashMap::new();
        for (i, (e, _)) in s.list.found().enumerate() {
            if let (Some(tile), Some(&size)) = (p.layout.visible(i), sizes.get(&e.hwnd)) {
                places.insert(e.hwnd, pixels(layout::fit(size, layout::preview(tile)), scale));
            }
        }
        for (window, preview) in &p.previews {
            preview.place(places.get(window).copied());
        }
        let jobs = [(small, self.icons.px), (large, p.large.px)];
        for (wanted, px) in jobs {
            self.load(wanted, px);
        }
    }

    fn load(&self, wanted: Vec<(IconKey, isize)>, px: u32) {
        if wanted.is_empty() {
            return;
        }
        let app = |key: &IconKey| match key {
            IconKey::App(id) => self.catalog.by_id(id),
            IconKey::Window(_) => None,
        };
        let jobs = wanted.into_iter().map(|(key, window)| Job { app: app(&key), key, window }).collect();
        self.ctx.worker(move || Msg::Icons(icons::load(jobs, px)));
    }
}

fn entry(win: &Win, app: Option<&App>) -> Entry {
    // Without an entry among the apps, the name of the program has to do.
    let stem = || win.exe.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let name = app.map_or_else(stem, |a| a.name.clone());
    let icon = app.map_or(IconKey::Window(win.hwnd), |a| IconKey::App(a.id.clone()));
    Entry { hwnd: win.hwnd, title: short_title(&win.title, &name), app: name, icon }
}

fn place_of(id: Id) -> Option<usize> {
    id.checked_sub(CLOSE).or(id.checked_sub(TILE)).map(|place| place as usize)
}

fn centred(monitor: &Monitor, size: (f32, f32)) -> PxRect {
    let (w, h) = ((size.0 * monitor.scale).round() as i32, (size.1 * monitor.scale).round() as i32);
    let work = monitor.work;
    PxRect::new(work.x + (work.w - w) / 2, work.y + (work.h - h) / 2, w, h)
}

fn pixels(r: Rect, scale: f32) -> PxRect {
    let at = |v: f32| (v * scale).round() as i32;
    PxRect::new(at(r.x), at(r.y), at(r.right()) - at(r.x), at(r.bottom()) - at(r.y))
}
