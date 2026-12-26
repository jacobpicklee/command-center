//! The dock: one centred pill of apps per monitor, in place of the Windows taskbar.

mod icons;
#[cfg(test)]
mod live_tests;
#[doc(hidden)]
pub mod model;
mod space;
#[doc(hidden)]
pub mod view;

use cc_apps::{App, AppKind, Catalog, Usage};
use cc_core::{
    Button, Ctx, Edge, Event, Id, Input, Item as MenuItem, Kind, Menu, Module, Monitor, Outcome, PxRect, Result,
    Surface, SurfaceId, System, Tip, log, monitors, theme,
};
use cc_shell::taskbar::HiddenTaskbar;
use cc_wins::{Tracker, Win};
use icons::{Icons, Job, Loaded};
use model::{Click, Group, Key};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use view::{HEIGHT, ICON, Item, View};

/// Timer ids.
const TIP: u32 = 1;
const SHOW: u32 = 2;
const CHECK: u32 = 3;
/// The apps are usually known before this. Until then most of the dock would be in the wrong place.
const SHOW_ANYWAY: Duration = Duration::from_secs(2);
/// Explorer is done moving its taskbars by then.
const CHECK_AFTER: Duration = Duration::from_secs(3);
const TIP_AFTER: Duration = Duration::from_millis(500);
/// How long a click counts as done before Windows confirms it.
const SETTLE: Duration = Duration::from_millis(500);

/// Menu rows.
const NEW_WINDOW: Id = 1;
const PIN: Id = 2;
const CLOSE: Id = 3;
const WINDOW: Id = 100;
const MAX_WINDOW_ROWS: usize = 20;
const MAX_TITLE: usize = 48;

enum Msg {
    Windows,
    Catalog,
    Icons(Loaded),
    /// The main taskbar has given up its space.
    MainFree,
    /// The one on the monitor with this rectangle has.
    Free(PxRect),
    /// All have, or had their time.
    AllFree,
    Nothing,
}

/// The Windows taskbar, out of the way until this is dropped. Tests use something harmless.
#[doc(hidden)]
pub trait Taskbar {
    /// False once Windows has it back although this still exists.
    fn is_hidden(&self) -> bool;
    /// Whether the dock takes over the taskbar's space.
    fn gives_space(&self) -> bool;
}

impl Taskbar for HiddenTaskbar {
    fn is_hidden(&self) -> bool {
        HiddenTaskbar::is_hidden(self)
    }
    fn gives_space(&self) -> bool {
        true
    }
}

struct Bar {
    surface: Surface,
    monitor: Monitor,
    /// In place, so it may show.
    placed: bool,
}

struct Open {
    menu: Menu,
    key: Key,
    windows: Vec<isize>,
}

/// Which app a window belongs to, remembered because looking it up walks the whole catalog.
struct Known {
    hwnd: isize,
    exe: PathBuf,
    aumid: Option<String>,
    key: Key,
}

/// The order of the fields is the order of unloading: the dock goes, then the taskbar comes back.
struct Dock {
    menu: Option<Open>,
    tip: Option<Tip>,
    bars: Vec<Bar>,
    tracker: Tracker,
    catalog: Catalog,
    ctx: Ctx,

    catalog_answered: bool,
    known: Vec<Known>,
    groups: Vec<Group>,
    /// What is on the dock, from left to right, with ids that stay with the app.
    keys: Vec<(Id, Key)>,
    next_id: Id,
    items: Vec<Item>,
    icons: Icons,
    icon_px: u32,
    /// Last used window first.
    recent: Vec<isize>,
    /// What we just asked Windows to make active (or not), until it has caught up.
    expected: Option<(Option<isize>, Instant)>,
    hover: Option<(SurfaceId, Id)>,
    /// The taskbars are gone, so new bars can go to their place at once.
    settled: bool,
    /// Waiting for the catalog before showing anything.
    quiet: bool,
    #[cfg(test)]
    draws: u32,

    taskbar: Box<dyn Taskbar>,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    load_with(ctx, Box::new(HiddenTaskbar::hide()?))
}

#[doc(hidden)]
pub fn load_with(ctx: &Ctx, taskbar: Box<dyn Taskbar>) -> Result<Box<dyn Module>> {
    Ok(Box::new(Dock::new(ctx, taskbar)?))
}

impl Dock {
    fn new(ctx: &Ctx, taskbar: Box<dyn Taskbar>) -> Result<Dock> {
        // Any failure below drops `taskbar`, and the real one is back.
        let mut dock = Dock {
            menu: None,
            tip: None,
            bars: Vec::new(),
            tracker: Tracker::start(ctx.poster().callback(|()| Msg::Windows))?,
            catalog: Catalog::start(ctx.poster().callback(|()| Msg::Catalog))?,
            ctx: ctx.clone(),
            catalog_answered: false,
            known: Vec::new(),
            groups: Vec::new(),
            keys: Vec::new(),
            next_id: 1,
            items: Vec::new(),
            icons: Icons::default(),
            icon_px: 0,
            recent: Vec::new(),
            expected: None,
            hover: None,
            settled: false,
            quiet: true,
            #[cfg(test)]
            draws: 0,
            taskbar,
        };
        // At first Windows lists them from front to back.
        dock.recent = dock.tracker.windows().iter().map(|w| w.hwnd).collect();
        dock.match_monitors()?;
        dock.refresh();
        ctx.once(SHOW, SHOW_ANYWAY);
        if dock.taskbar.gives_space() {
            dock.wait_for_space();
        } else {
            dock.settled = true;
            dock.take_place(|_| true);
        }
        Ok(dock)
    }
}

fn px(logical: f32, monitor: &Monitor) -> i32 {
    (logical * monitor.scale).round() as i32
}

impl Module for Dock {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    self.message(*m);
                }
            }
            Event::Surface(id, input) => self.input(id, input),
            Event::Timer(TIP) => self.show_tip(),
            Event::Timer(SHOW) => self.show(),
            Event::Timer(CHECK) => self.check_place(),
            Event::Timer(_) => {}
            Event::System(System::ConfigChanged) => self.refresh(),
            Event::System(System::DisplayChanged | System::Resumed) => {
                if let Err(e) = self.match_monitors() {
                    // The other monitors keep their bar; the next display change tries again.
                    log!("no bar on a monitor: {e}");
                }
                self.refresh();
                let settled = self.settled;
                self.take_place(|_| settled);
                self.ctx.once(CHECK, CHECK_AFTER);
            }
            // `cc-shell` hides the new taskbar, and our surfaces reserve their space again by themselves.
            // Look once more when Explorer is done.
            Event::System(System::ExplorerRestarted) => self.wait_for_space(),
            Event::System(_) | Event::Page(..) | Event::Widget(..) => {}
        }
        // A dock on top of the taskbar would be worse than none.
        if !self.taskbar.is_hidden() {
            self.ctx.fail("Windows has its taskbar back");
        }
    }
}

impl Dock {
    fn message(&mut self, m: Msg) {
        match m {
            Msg::Windows => self.refresh(),
            Msg::Catalog => {
                self.catalog_answered = true;
                self.known.clear();
                self.icons.retry();
                self.refresh();
                self.show();
            }
            Msg::Icons(loaded) => {
                self.icons.add(loaded);
                self.update_items();
                self.draw();
            }
            Msg::MainFree => self.take_place(|m| m.primary),
            Msg::Free(monitor) => self.take_place(|m| m.rect == monitor),
            Msg::AllFree => {
                self.settled = true;
                self.take_place(|_| true);
                self.ctx.once(CHECK, CHECK_AFTER);
            }
            Msg::Nothing => {}
        }
    }

    // Monitors and space.

    /// One bar for each monitor. Those whose monitor is still the same stay as they are, so nothing
    /// jumps there.
    fn match_monitors(&mut self) -> Result<()> {
        self.close_popups();
        let now = monitors();
        let same = |a: &Monitor, b: &Monitor| a.rect == b.rect && a.scale == b.scale;
        self.bars.retain(|b| now.iter().any(|m| same(m, &b.monitor)));
        let mut result = Ok(());
        for monitor in now {
            if let Some(bar) = self.bars.iter_mut().find(|b| same(&b.monitor, &monitor)) {
                bar.monitor = monitor;
                continue;
            }
            let h = px(HEIGHT, &monitor);
            let rect = PxRect::new(monitor.rect.x + monitor.rect.w / 2, monitor.rect.bottom() - h, 1, h);
            match self.ctx.surface(Kind::Bar, rect, &monitor) {
                Ok(surface) => self.bars.push(Bar { surface, monitor, placed: false }),
                Err(e) => result = Err(e),
            }
        }
        let scale = self.bars.iter().map(|b| b.monitor.scale).fold(1.0, f32::max);
        let icon_px = (ICON * scale).ceil() as u32;
        if icon_px != self.icon_px {
            self.icon_px = icon_px;
            self.icons.clear();
        }
        result
    }

    fn wait_for_space(&self) {
        // Those that have their place already got it back from `cc-core`, and would look like the taskbar.
        let others = self.bars.iter().filter(|b| !b.placed && !b.monitor.primary).map(|b| b.monitor).collect();
        let poster = self.ctx.poster();
        self.ctx.worker(move || {
            space::wait_for_main();
            poster.send(Msg::MainFree);
            space::wait_for_others(others, |monitor| poster.send(Msg::Free(monitor)));
            Msg::AllFree
        });
    }

    /// Reserves the space where it is `free` or was ours and got lost, and shows those bars.
    fn take_place(&mut self, free: impl Fn(&Monitor) -> bool) {
        let real = self.taskbar.gives_space() && self.taskbar.is_hidden();
        let now = monitors();
        for bar in &mut self.bars {
            let m = &bar.monitor;
            if !bar.placed && !free(m) {
                continue;
            }
            let bottom = now.iter().find(|n| n.rect == m.rect).map_or(0, |n| n.work.bottom());
            let lost = bottom > m.rect.bottom() - px(HEIGHT, m);
            if real && (lost || !bar.placed) {
                bar.surface.reserve(Edge::Bottom);
            }
            bar.placed = true;
        }
        self.draw();
    }

    /// Asks again for bars that Explorer did not let down to the edge. Only a new registration finds out
    /// whether something really is there.
    fn check_place(&mut self) {
        if !(self.taskbar.gives_space() && self.taskbar.is_hidden()) {
            return;
        }
        let now = monitors();
        for bar in self.bars.iter_mut().filter(|b| b.placed) {
            let m = &bar.monitor;
            // One pixel less is fine: `reserve` takes that much next to a gap.
            let lowest = m.rect.bottom() - px(HEIGHT, m) - 1;
            if now.iter().any(|n| n.rect == m.rect && n.work.bottom() < lowest) {
                bar.surface.reserve(Edge::Bottom);
            }
        }
        self.draw();
    }

    fn show(&mut self) {
        self.ctx.cancel(SHOW);
        if std::mem::take(&mut self.quiet) {
            self.draw();
        }
    }

    // Keeping up with windows, apps and pins.

    /// Works out what the dock shows, and draws it if it looks different. A changed title does not.
    fn refresh(&mut self) {
        let windows = self.tracker.windows();
        let active = self.tracker.active();
        self.recent.retain(|r| windows.iter().any(|w| w.hwnd == *r));
        if let Some(active) = active {
            if self.expected.is_some_and(|(e, _)| e == Some(active)) {
                self.expected = None;
            }
            if self.recent.first() != Some(&active) {
                self.recent.retain(|&r| r != active);
                self.recent.insert(0, active);
            }
        }

        self.known.retain(|k| windows.iter().any(|w| is_known(k, w)));
        for w in &windows {
            if !self.known.iter().any(|k| is_known(k, w)) {
                let key = self.key_of(w);
                self.known.push(Known { hwnd: w.hwnd, exe: w.exe.clone(), aumid: w.aumid.clone(), key });
            }
        }
        let key = |w: &Win| self.known.iter().find(|k| k.hwnd == w.hwnd).map(|k| (k.key.clone(), w.hwnd));
        self.groups = model::regroup(&self.groups, windows.iter().filter_map(key));

        let keys = {
            let loaded = !self.catalog.all().is_empty();
            let installed = |id: &str| !loaded || self.catalog.by_id(id).is_some();
            model::order(&self.ctx.config().dock_pins, &self.groups, installed)
        };
        let before = std::mem::take(&mut self.keys);
        for key in keys {
            let id = before.iter().find(|(_, k)| *k == key).map(|(id, _)| *id).unwrap_or_else(|| {
                self.next_id += 1;
                self.next_id
            });
            self.keys.push((id, key));
        }
        self.load_icons();
        if self.update_items() {
            self.draw();
        }
    }

    fn key_of(&self, w: &Win) -> Key {
        match self.catalog.for_window(&w.exe, w.aumid.as_deref()) {
            Some(app) => Key::App(app.id),
            None => {
                let aumid = w.aumid.as_deref().filter(|a| !a.is_empty());
                let name = aumid.map_or_else(|| w.exe.to_string_lossy(), Into::into).to_lowercase();
                // Nothing to go by yet. The tracker reports the exe as soon as it knows.
                Key::Other(if name.is_empty() { format!("window {}", w.hwnd) } else { name })
            }
        }
    }

    fn load_icons(&mut self) {
        let keys = &self.keys;
        self.icons.keep(|key| keys.iter().any(|(_, k)| k == key));
        // Until the catalog has answered, most of these would be loaded twice.
        if !self.catalog_answered {
            return;
        }
        let mut jobs = Vec::new();
        for (_, key) in &self.keys {
            let app = match key {
                Key::App(id) => self.catalog.by_id(id),
                Key::Other(_) => None,
            };
            let window = windows_of(&self.groups, key).first().copied();
            if (app.is_some() || window.is_some()) && self.icons.wants(key, window) {
                jobs.push(Job { key: key.clone(), app, window });
            }
        }
        if !jobs.is_empty() {
            let px = self.icon_px;
            self.ctx.worker(move || Msg::Icons(icons::load(jobs, px)));
        }
    }

    /// True if the dock looks different now.
    fn update_items(&mut self) -> bool {
        let (windows, active) = (self.tracker.windows(), self.tracker.active());
        let flashing = |hwnd| windows.iter().any(|w| w.hwnd == hwnd && w.flashing);
        let item = |(id, key): &(Id, Key)| Item {
            id: *id,
            icon: self.icons.get(key),
            mark: model::mark(windows_of(&self.groups, key), active, flashing),
        };
        let items: Vec<Item> = self.keys.iter().map(item).collect();
        let same = items.len() == self.items.len() && items.iter().zip(&self.items).all(|(a, b)| a.looks_like(b));
        self.items = items;
        !same
    }

    fn draw(&mut self) {
        for i in 0..self.bars.len() {
            self.draw_bar(i);
        }
    }

    fn draw_bar(&mut self, i: usize) {
        let Some(bar) = self.bars.get_mut(i).filter(|b| b.placed && !self.quiet) else { return };
        let m = &bar.monitor;
        let view = View { items: &self.items, layout: view::layout(self.items.len(), m.rect.w as f32 / m.scale) };
        if view.layout.shown == 0 {
            return bar.surface.hide();
        }
        let w = px(view.layout.width, m);
        // Explorer decides how high we are, so only the width is ours.
        bar.surface.set_rect(PxRect { x: m.rect.x + (m.rect.w - w) / 2, w, ..bar.surface.rect() });
        bar.surface.draw(|c| view::paint(&view, c));
        #[cfg(test)]
        {
            self.draws += 1;
        }
    }

    // Pointer.

    fn input(&mut self, surface: SurfaceId, input: Input) {
        if let Some(open) = self.menu.as_mut().filter(|o| o.menu.id() == surface) {
            return match open.menu.input(&input) {
                Outcome::Open => {}
                Outcome::Closed => self.menu = None,
                Outcome::Picked(row) => {
                    if let Some(open) = self.menu.take() {
                        self.picked(row, &open.key, &open.windows);
                    }
                }
            };
        }
        let Some(bar) = self.bars.iter().position(|b| b.surface.id() == surface) else { return };
        match input {
            Input::Hover(id) => {
                self.draw_bar(bar);
                self.hover = id.map(|id| (surface, id));
                let reading = self.tip.take().is_some();
                self.ctx.cancel(TIP);
                if reading {
                    self.show_tip();
                } else if id.is_some() && self.menu.is_none() {
                    self.ctx.once(TIP, TIP_AFTER);
                }
            }
            Input::Down { .. } => self.close_popups(),
            Input::Click { id, button, double, .. } => {
                let Some(key) = self.keys.iter().find(|(i, _)| *i == id).map(|(_, k)| k.clone()) else { return };
                match button {
                    Button::Left => self.click(&key, double),
                    Button::Middle => self.start(&key),
                    Button::Right => self.open_menu(bar, id, &key),
                }
            }
            _ => {}
        }
    }

    fn close_popups(&mut self) {
        self.ctx.cancel(TIP);
        self.tip = None;
        self.menu = None;
    }

    fn click(&mut self, key: &Key, double: bool) {
        // Windows takes a moment to report what the last click did.
        let active = match self.expected {
            Some((expected, at)) if at.elapsed() < SETTLE => expected,
            _ => self.tracker.active(),
        };
        match model::click(windows_of(&self.groups, key), active, &self.recent) {
            // The second half of a double click must not start it twice.
            Click::Start if double => {}
            Click::Start => self.start(key),
            Click::Activate(window) => self.activate(window),
            Click::Minimize(window) => {
                self.expected = Some((None, Instant::now()));
                cc_wins::minimize(window);
            }
        }
    }

    fn activate(&mut self, window: isize) {
        self.expected = Some((Some(window), Instant::now()));
        cc_wins::activate(window);
    }

    fn start(&self, key: &Key) {
        let Some(app) = self.app(key) else { return };
        if let Err(e) = cc_apps::launch(&app, false) {
            return log!("starting {}: {e}", app.name);
        }
        // Tests start apps too, but not because the user likes them.
        if let Key::App(id) = key
            && !cfg!(test)
        {
            let id = id.clone();
            self.ctx.worker(move || {
                Usage::load().record(&id);
                Msg::Nothing
            });
        }
    }

    /// The app behind a key. For windows the catalog does not know, their exe will do.
    fn app(&self, key: &Key) -> Option<App> {
        if let Key::App(id) = key {
            return self.catalog.by_id(id);
        }
        let exe = self.known.iter().find(|k| k.key == *key).map(|k| k.exe.clone())?;
        let name = exe.file_stem()?.to_string_lossy().into_owned();
        Some(App { id: exe.to_string_lossy().into_owned(), name, exe: Some(exe), kind: AppKind::Shortcut })
    }

    fn show_tip(&mut self) {
        let Some((surface, id)) = self.hover.filter(|_| self.menu.is_none()) else { return };
        let Some(key) = self.keys.iter().find(|(i, _)| *i == id).map(|(_, k)| k) else { return };
        let title = match windows_of(&self.groups, key) {
            [only] => self.tracker.windows().into_iter().find(|w| w.hwnd == *only).map(|w| w.title),
            _ => self.app(key).map(|app| app.name),
        };
        let Some(title) = title.filter(|t| !t.trim().is_empty()) else { return };
        let Some((bar, anchor)) = self.anchor(surface, id) else { return };
        self.tip = Tip::open(&self.ctx, &bar.monitor, anchor, &title).inspect_err(|e| log!("tip: {e}")).ok();
    }

    /// Where on the screen an item is. Popups open above it.
    fn anchor(&self, surface: SurfaceId, id: Id) -> Option<(&Bar, PxRect)> {
        let bar = self.bars.iter().find(|b| b.surface.id() == surface)?;
        Some((bar, bar.surface.to_screen(bar.surface.area(id)?)))
    }

    fn open_menu(&mut self, bar: usize, id: Id, key: &Key) {
        let Some(surface) = self.bars.get(bar).map(|b| b.surface.id()) else { return };
        let windows = windows_of(&self.groups, key).to_vec();
        let pinned = match key {
            Key::App(id) => Some(self.ctx.config().dock_pins.contains(id)),
            Key::Other(_) => None,
        };
        let titles = self.tracker.windows();
        let title = |hwnd: &isize| titles.iter().find(|w| w.hwnd == *hwnd).map_or("", |w| &w.title);
        let rows = menu_rows(&windows.iter().map(title).collect::<Vec<_>>(), self.app(key).is_some(), pinned);
        if rows.is_empty() {
            return;
        }
        let Some((bar, anchor)) = self.anchor(surface, id) else { return };
        match Menu::open(&self.ctx, &bar.monitor, anchor, rows) {
            Ok(menu) => self.menu = Some(Open { menu, key: key.clone(), windows }),
            Err(e) => log!("menu: {e}"),
        }
    }

    fn picked(&mut self, row: Id, key: &Key, windows: &[isize]) {
        match row {
            NEW_WINDOW => self.start(key),
            CLOSE => windows.iter().for_each(|&w| cc_wins::close(w)),
            PIN => {
                let Key::App(id) = key else { return };
                self.ctx.update_config(|c| match c.dock_pins.contains(id) {
                    true => c.dock_pins.retain(|p| p != id),
                    false => c.dock_pins.push(id.clone()),
                });
            }
            _ => {
                if let Some(&window) = windows.get(row.saturating_sub(WINDOW) as usize) {
                    self.activate(window);
                }
            }
        }
    }
}

fn is_known(known: &Known, w: &Win) -> bool {
    known.hwnd == w.hwnd && known.exe == w.exe && known.aumid == w.aumid
}

fn windows_of<'a>(groups: &'a [Group], key: &Key) -> &'a [isize] {
    groups.iter().find(|g| g.key == *key).map_or(&[], |g| &g.windows)
}

/// `pinned` is `None` for what cannot be pinned.
fn menu_rows(titles: &[&str], can_start: bool, pinned: Option<bool>) -> Vec<MenuItem> {
    let mut rows = Vec::new();
    if titles.len() > 1 {
        for (i, title) in titles.iter().take(MAX_WINDOW_ROWS).enumerate() {
            rows.push(MenuItem::new(WINDOW + i as Id, model::cut(title, MAX_TITLE)).glyph('\u{f2d0}'));
        }
    }
    if can_start {
        rows.push(MenuItem::new(NEW_WINDOW, if titles.is_empty() { "Open" } else { "New window" }).glyph('\u{f067}'));
    }
    if let Some(pinned) = pinned {
        rows.push(MenuItem::new(PIN, if pinned { "Unpin" } else { "Pin" }).glyph('\u{f08d}'));
    }
    if !titles.is_empty() {
        let text = if titles.len() > 1 { format!("Close {} windows", titles.len()) } else { "Close window".into() };
        rows.push(MenuItem::new(CLOSE, text).glyph('\u{f00d}').color(theme::RED));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(titles: &[&str], can_start: bool, pinned: Option<bool>) -> Vec<Id> {
        menu_rows(titles, can_start, pinned).iter().map(|r| r.id).collect()
    }

    #[test]
    fn menus() {
        assert_eq!(ids(&[], true, Some(true)), [NEW_WINDOW, PIN]);
        assert_eq!(ids(&["one"], true, None), [NEW_WINDOW, CLOSE]);
        assert_eq!(ids(&["one", "two"], true, Some(false)), [WINDOW, WINDOW + 1, NEW_WINDOW, PIN, CLOSE]);
        assert_eq!(ids(&[], false, None), [], "a pin whose app is not known yet, without windows");
        let long = "x".repeat(500);
        let rows = menu_rows(&vec![long.as_str(); 60], true, Some(true));
        assert_eq!(rows.len(), MAX_WINDOW_ROWS + 3);
        assert!(rows.iter().all(|r| r.text.chars().count() <= MAX_TITLE));
    }
}
