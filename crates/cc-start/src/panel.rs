//! The open panel: its window, what it shows, and its menu. Dropping it frees all of it.

use crate::icons::{self, Job};
use crate::input::{Act, Dismiss, Keys, handle, search_again};
use crate::layout::{GAP, WIDTH, height};
use crate::model::{Entry, PIN_LIMIT, pinned, sort};
use crate::nav::{Focus, Power};
use crate::view::{View, id_of, paint};
use crate::{Msg, menu};
use cc_apps::{App, Catalog, Usage};
use cc_core::{Ctx, Input, Kind, Menu, Monitor, Outcome, PxRect, Rect, Surface, SurfaceId, at_cursor, log, primary};
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

/// Where taking the keyboard stands. Windows may refuse it, for one while a shell flyout is in front.
pub enum Grip {
    Held,
    /// Worth another try shortly.
    Trying,
    /// Refused: the panel waits, and goes if the user turns to anything else.
    Refused,
    Left,
}

const TRIES: u8 = 3;

/// What the module has to do after an input.
pub enum Done {
    Stay,
    Close,
    Launch { app: App, admin: bool },
    Power(Power),
}

struct OpenMenu {
    menu: Menu,
    /// The app it was opened on, and what the grid showed then.
    app: String,
    shown: Vec<String>,
}

pub struct Panel {
    menu: Option<OpenMenu>,
    pub surface: Surface,
    monitor: Monitor,
    pub view: View,
    pub keys: Keys,
    /// Loaded when the panel opens, so it is never staler than that.
    pub usage: Usage,
    apps: Arc<Vec<App>>,
    /// The number icon results must carry.
    number: u32,
    loading_icons: bool,
    /// Attempts left at taking the keyboard, and who had it when we gave up.
    tries: u8,
    bystander: Option<HWND>,
    dismiss: Dismiss,
}

/// Bottom centre of the work area, shrunk to fit a small screen.
fn place(monitor: &Monitor) -> (PxRect, f32, f32) {
    let (work, s) = (monitor.work, monitor.scale);
    let w = WIDTH.min(work.w as f32 / s - 2.0 * GAP);
    let h = height(work.h as f32 / s - 2.0 * GAP);
    let (pw, ph) = ((w * s).round() as i32, (h * s).round() as i32);
    let rect = PxRect::new(work.x + (work.w - pw) / 2, work.bottom() - (GAP * s).round() as i32 - ph, pw, ph);
    (rect, w, h)
}

impl Panel {
    /// Shows the panel at once, with letter tiles where the icons will go.
    pub fn open(ctx: &Ctx, catalog: &Catalog, loaded: bool, user: &str, number: u32) -> Option<Panel> {
        let monitor = at_cursor().or_else(primary)?;
        let (rect, width, height) = place(&monitor);
        let surface = ctx.surface(Kind::Panel, rect, &monitor).inspect_err(|e| log!("start: {e}")).ok()?;
        let view = View { width, height, user: user.to_owned(), ..Default::default() };
        let mut panel = Panel {
            menu: None,
            surface,
            monitor,
            view,
            keys: Keys::default(),
            usage: Usage::load(),
            apps: Arc::default(),
            number,
            loading_icons: false,
            tries: TRIES,
            bystander: None,
            dismiss: Dismiss::None,
        };
        panel.fill(ctx, catalog, loaded);
        panel.draw(ctx);
        panel.surface.visible().then_some(panel)
    }

    fn fill(&mut self, ctx: &Ctx, catalog: &Catalog, loaded: bool) {
        self.apps = catalog.all();
        self.view.loading = !loaded && self.apps.is_empty();
        self.view.apps = self.apps.iter().map(|a| Entry::new(&a.id, &a.name)).collect();
        sort(&mut self.view.apps);
        self.find_pins(ctx);
    }

    /// What the pinned grid holds, as ids.
    fn shown_pins(&self, ctx: &Ctx) -> Vec<String> {
        let installed = |id: &str| self.view.apps.iter().any(|a| a.id == id);
        let used = self.usage.top(2 * PIN_LIMIT);
        let config = ctx.config();
        pinned(&config.start_pins, &config.dock_pins, &used, installed)
    }

    fn find_pins(&mut self, ctx: &Ctx) {
        let ids = self.shown_pins(ctx);
        let at = |id: &String| self.view.apps.iter().position(|a| &a.id == id);
        self.view.pins = ids.iter().filter_map(at).collect();
    }

    /// Keeps the selection on something that exists.
    fn settle(&mut self) {
        let shape = self.view.shape();
        self.view.focus = match self.view.focus {
            Some(Focus::Pinned(i)) => (shape.pins > 0).then(|| Focus::Pinned(i.min(shape.pins - 1))),
            Some(Focus::Row(i)) => (shape.rows > 0).then(|| Focus::Row(i.min(shape.rows - 1))),
            other => other,
        };
        self.view.reveal();
    }

    pub fn apps_changed(&mut self, ctx: &Ctx, catalog: &Catalog, number: u32) {
        // The menu may be about an app that just went away.
        self.close_menu();
        self.number = number;
        self.loading_icons = false;
        self.fill(ctx, catalog, true);
        if self.view.searching() {
            let usage = &self.usage;
            search_again(&mut self.view, &|id| usage.boost(id));
        }
        self.settle();
        self.draw(ctx);
    }

    pub fn pins_changed(&mut self, ctx: &Ctx) {
        self.find_pins(ctx);
        self.settle();
        self.draw(ctx);
    }

    pub fn draw(&mut self, ctx: &Ctx) {
        let view = &self.view;
        self.surface.draw(|c| paint(view, c));
        self.want_icons(ctx);
    }

    fn px(&self, size: icons::Size) -> u32 {
        (size.logical() * self.surface.scale()).round() as u32
    }

    /// One worker at a time, for what is on screen now, so scrolling never piles up work.
    fn want_icons(&mut self, ctx: &Ctx) {
        if self.loading_icons {
            return;
        }
        let missing = icons::missing(&self.view.apps, &self.view.on_screen());
        let job = |(i, size): (usize, icons::Size)| {
            let id = &self.view.apps.get(i)?.id;
            let app = self.apps.iter().find(|a| &a.id == id)?.clone();
            Some(Job { app, size, px: self.px(size) })
        };
        let jobs: Vec<Job> = missing.into_iter().filter_map(job).collect();
        if jobs.is_empty() {
            return;
        }
        self.loading_icons = true;
        let number = self.number;
        ctx.worker(move || Msg::Icons(number, icons::load(jobs, cc_apps::icon)));
    }

    pub fn icons_arrived(&mut self, ctx: &Ctx, number: u32, loaded: Vec<icons::Loaded>) {
        if number != self.number {
            return;
        }
        self.loading_icons = false;
        icons::store(&mut self.view.apps, loaded);
        let on_screen = self.view.on_screen();
        icons::trim(&mut self.view.apps, &on_screen);
        self.draw(ctx);
    }

    fn is_foreground(&self) -> bool {
        unsafe { GetForegroundWindow() == self.surface.hwnd() }
    }

    pub fn insist_on_focus(&mut self) -> Grip {
        if self.menu.is_some() || self.is_foreground() {
            return Grip::Held;
        }
        if self.tries > 0 {
            self.tries -= 1;
            self.surface.focus();
            return Grip::Trying;
        }
        let front = unsafe { GetForegroundWindow() };
        match *self.bystander.get_or_insert(front) == front {
            true => Grip::Refused,
            false => Grip::Left,
        }
    }

    pub fn input(&mut self, ctx: &Ctx, input: &Input) -> Done {
        if *input == Input::Blur {
            // Losing the keyboard to our own menu is not leaving.
            return if self.menu.is_some() || self.is_foreground() { Done::Stay } else { Done::Close };
        }
        if self.dismiss.eats(input) {
            return Done::Stay;
        }
        let usage = &self.usage;
        let act = handle(&mut self.view, &mut self.keys, input, Instant::now(), &|id| usage.boost(id));
        match act {
            Act::Nothing => Done::Stay,
            Act::Redraw => {
                self.draw(ctx);
                Done::Stay
            }
            Act::Close => Done::Close,
            Act::Launch { app, admin } => self.launch(app, admin),
            Act::Power(power) => Done::Power(power),
            Act::Menu { on, app, at } => {
                self.draw(ctx);
                self.open_menu(ctx, on, app, at);
                Done::Stay
            }
        }
    }

    fn launch(&self, entry: usize, admin: bool) -> Done {
        let id = self.view.apps.get(entry).map(|a| &a.id);
        match id.and_then(|id| self.apps.iter().find(|a| &a.id == id)) {
            Some(app) => Done::Launch { app: app.clone(), admin },
            None => Done::Stay,
        }
    }

    fn open_menu(&mut self, ctx: &Ctx, on: Focus, entry: usize, at: Option<(f32, f32)>) {
        let Some(app) = self.view.apps.get(entry).map(|a| a.id.clone()) else { return };
        let anchor = match at {
            Some((x, y)) => Rect::new(x, y, 1.0, 1.0),
            None => {
                let area = self.surface.area(id_of(on)).unwrap_or_default();
                Rect::new(area.x + area.w / 3.0, area.y, 1.0, area.h)
            }
        };
        let shown = self.shown_pins(ctx);
        let items = menu::items(&app, &shown, &ctx.config().dock_pins);
        match Menu::open(ctx, &self.monitor, self.surface.to_screen(anchor), items) {
            Ok(menu) => self.menu = Some(OpenMenu { menu, app, shown }),
            Err(e) => log!("start: menu: {e}"),
        }
    }

    pub fn menu_is(&self, surface: SurfaceId) -> bool {
        self.menu.as_ref().is_some_and(|m| m.menu.id() == surface)
    }

    /// Takes the keyboard back before the menu goes, while our process still has the foreground.
    fn close_menu(&mut self) {
        if self.menu.is_some() {
            self.surface.focus();
            self.menu = None;
        }
    }

    pub fn menu_input(&mut self, ctx: &Ctx, input: &Input) -> Done {
        let Some(open) = &mut self.menu else { return Done::Stay };
        match open.menu.input(input) {
            Outcome::Open => Done::Stay,
            // Clicked outside both: everything goes. Clicked back on the panel: only the menu does.
            Outcome::Closed if *input == Input::Blur => {
                if !self.is_foreground() {
                    return Done::Close;
                }
                self.menu = None;
                self.dismiss = Dismiss::Expected;
                Done::Stay
            }
            Outcome::Closed => {
                self.close_menu();
                Done::Stay
            }
            Outcome::Picked(picked) => {
                let (app, shown) = (open.app.clone(), open.shown.clone());
                if matches!(picked, menu::OPEN | menu::ADMIN) {
                    let entry = self.view.apps.iter().position(|a| a.id == app);
                    return entry.map_or(Done::Close, |e| self.launch(e, picked == menu::ADMIN));
                }
                self.close_menu();
                menu::change_pins(ctx, picked, &app, &shown);
                Done::Stay
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(x: i32, w: i32, h: i32, scale: f32) -> Monitor {
        let rect = PxRect::new(x, 0, w, h);
        let work = PxRect::new(x, 46, w, h - 46 - 48);
        Monitor { handle: 0, rect, work, scale, primary: false }
    }

    #[test]
    fn sits_at_the_bottom_centre_and_stays_on_screen() {
        for m in [
            monitor(0, 2560, 1440, 1.0),
            monitor(2560, 1080, 1920, 1.0),
            monitor(-1920, 1920, 1080, 1.5),
            monitor(0, 1080, 1920, 2.5),
            monitor(0, 1366, 500, 1.0),
        ] {
            let (r, w, h) = place(&m);
            assert!(r.x >= m.work.x && r.right() <= m.work.right(), "{m:?} {r:?}");
            assert!(r.y >= m.work.y && r.bottom() <= m.work.bottom(), "{m:?} {r:?}");
            assert_eq!(m.work.bottom() - r.bottom(), (GAP * m.scale).round() as i32);
            assert!(((r.x - m.work.x) - (m.work.right() - r.right())).abs() <= 1, "centred");
            assert!(w <= WIDTH && h <= crate::layout::HEIGHT);
        }
        assert_eq!(place(&monitor(0, 2560, 1440, 1.0)).0, PxRect::new(1020, 784, 520, 600));
    }
}
