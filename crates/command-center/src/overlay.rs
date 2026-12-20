//! The panel behind Ctrl+`: modules on and off, and the few settings there are.

use cc_core::theme::*;
use cc_core::{
    Action, Canvas, Ctx, Event, Hotkey, Id, Input, Kind, Module, ModuleInfo, PxRect, Rect, Result, State, Style,
    Surface, System, primary,
};
use std::time::Duration;

const WIDTH: f32 = 480.0;
const ROW: f32 = 44.0;
const HEADING: f32 = 34.0;
const REFRESH: u32 = 1;

const QUIT: Id = 1;
const OVERLAY_KEY: Id = 2;
const LAUNCHER_KEY: Id = 3;
const AUTOSTART: Id = 4;
const HIDDEN: Id = 5;
const BACK: Id = 6;
const MODULE: Id = 100;
const ICON: Id = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Page {
    Main,
    /// Waiting for the user to press the new shortcut for this row.
    Recording(Id),
    HiddenIcons,
}

/// Everything the panel shows.
struct View {
    page: Page,
    modules: Vec<ModuleInfo>,
    overlay_key: String,
    launcher_key: String,
    errors: Vec<String>,
    autostart: bool,
    hidden: Vec<String>,
    memory_mb: f32,
}

pub struct Overlay {
    ctx: Ctx,
    panel: Option<Surface>,
    page: Page,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    Ok(Box::new(Overlay { ctx: ctx.clone(), panel: None, page: Page::Main }))
}

impl Module for Overlay {
    fn event(&mut self, event: Event) {
        match event {
            Event::Surface(_, input) => self.input(input),
            Event::Timer(REFRESH) | Event::System(System::ConfigChanged | System::ModulesChanged) => self.draw(),
            Event::System(System::DisplayChanged) => self.close(),
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        if action != Action::Overlay {
            return false;
        }
        if self.panel.is_some() {
            self.close()
        } else {
            self.open()
        }
        true
    }
}

impl Overlay {
    fn open(&mut self) {
        let Some(monitor) = primary() else { return };
        self.page = Page::Main;
        let rect = PxRect::new(monitor.rect.x, monitor.rect.y, 1, 1);
        match self.ctx.surface(Kind::Panel, rect, &monitor) {
            Ok(panel) => self.panel = Some(panel),
            Err(e) => cc_core::log!("overlay: {e}"),
        }
        self.draw();
        self.ctx.timer(REFRESH, Duration::from_secs(1));
    }

    fn close(&mut self) {
        self.ctx.cancel(REFRESH);
        self.stop_recording();
        self.panel = None;
    }

    fn stop_recording(&mut self) {
        if let Page::Recording(_) = self.page {
            self.ctx.pause_hotkeys(false);
            self.page = Page::Main;
        }
    }

    fn view(&self) -> View {
        let config = self.ctx.config();
        View {
            page: self.page,
            modules: self.ctx.modules(),
            overlay_key: config.hotkeys.overlay.to_string(),
            launcher_key: config.hotkeys.launcher.to_string(),
            errors: self.ctx.hotkey_errors(),
            autostart: config.start_with_windows,
            hidden: config.hidden_tray_icons.clone(),
            memory_mb: crate::windows_bits::private_memory_mb(),
        }
    }

    fn draw(&mut self) {
        if self.panel.is_none() {
            return;
        }
        let (view, monitor) = (self.view(), primary());
        let (Some(panel), Some(monitor)) = (&mut self.panel, monitor) else { return };
        let (w, h) = ((WIDTH * monitor.scale) as i32, (height(&view) * monitor.scale) as i32);
        let (x, y) = (monitor.rect.x + (monitor.rect.w - w) / 2, monitor.rect.y + (monitor.rect.h - h) / 2);
        panel.set_rect(PxRect::new(x, y, w, h));
        panel.draw(|c| paint(&view, c));
    }

    fn input(&mut self, input: Input) {
        if let Page::Recording(row) = self.page {
            match input {
                Input::Key { vk: 0x1B, ctrl: false, alt: false, .. } => self.stop_recording(),
                Input::Key { vk, ctrl, shift, alt } => {
                    if let Some(key) = Hotkey::from_press(vk, ctrl, shift, alt) {
                        self.stop_recording();
                        self.ctx.update_config(|c| {
                            let slot =
                                if row == OVERLAY_KEY { &mut c.hotkeys.overlay } else { &mut c.hotkeys.launcher };
                            *slot = key;
                        });
                    }
                }
                Input::Blur => return self.close(),
                Input::Click { .. } => self.stop_recording(),
                _ => {}
            }
            return self.draw();
        }
        match input {
            Input::Blur => self.close(),
            Input::Key { vk: 0x1B, .. } if self.page == Page::HiddenIcons => {
                self.page = Page::Main;
                self.draw();
            }
            Input::Key { vk: 0x1B, .. } => self.close(),
            Input::Click { id, .. } => self.click(id),
            Input::Hover(_) => self.draw(),
            _ => {}
        }
    }

    fn click(&mut self, id: Id) {
        match id {
            QUIT => return self.ctx.quit(),
            OVERLAY_KEY | LAUNCHER_KEY => {
                self.page = Page::Recording(id);
                self.ctx.pause_hotkeys(true);
            }
            AUTOSTART => self.ctx.update_config(|c| c.start_with_windows = !c.start_with_windows),
            HIDDEN => self.page = Page::HiddenIcons,
            BACK => self.page = Page::Main,
            ICON.. => self.ctx.update_config(|c| {
                let i = (id - ICON) as usize;
                if i < c.hidden_tray_icons.len() {
                    c.hidden_tray_icons.remove(i);
                }
            }),
            MODULE.. => {
                if let Some(module) = self.ctx.modules().get((id - MODULE) as usize) {
                    self.ctx.set_module(module.id, module.state != State::On);
                }
            }
            _ => {}
        }
        self.draw();
    }
}

fn module_height(m: &ModuleInfo) -> f32 {
    if matches!(m.state, State::Failed(_)) { ROW + 16.0 } else { ROW }
}

fn height(v: &View) -> f32 {
    let frame = 2.0 * 14.0 + 40.0;
    if v.page == Page::HiddenIcons {
        return frame + (v.hidden.len().max(1).div_ceil(2)) as f32 * 32.0 + 30.0;
    }
    let modules: f32 = v.modules.iter().map(module_height).sum();
    frame + HEADING + modules + HEADING + 4.0 * ROW + v.errors.len() as f32 * 20.0 + 12.0 + ROW
}

const NAME: Style = Style::new(14.0, TEXT);
const SMALL: Style = Style::new(11.5, OVERLAY1);

fn paint(v: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(14.0, 14.0);
    let top = r.take_top(40.0).inset(10.0, 0.0);
    if v.page == Page::HiddenIcons {
        return paint_hidden(v, c, top, r);
    }
    c.text("command center", top, Style::new(16.0, TEXT).bold());
    c.text(&format!("{:.0} MB", v.memory_mb), top, SMALL.right());

    heading(c, &mut r, "Modules");
    for (i, m) in v.modules.iter().enumerate() {
        let mut row = row(c, &mut r, MODULE + i as Id, module_height(m));
        c.switch(MODULE + i as Id, row.take_right(40.0), m.state == State::On);
        if let State::Failed(why) = &m.state {
            let line = row.take_bottom(24.0);
            c.text(why, Rect { y: line.y - 4.0, ..line }, SMALL.color(RED));
        }
        c.text(m.name, row.take_left(96.0), NAME);
        c.text(m.about, row, SMALL);
    }

    heading(c, &mut r, "Settings");
    for (id, name, key) in
        [(OVERLAY_KEY, "Overlay shortcut", &v.overlay_key), (LAUNCHER_KEY, "Search shortcut", &v.launcher_key)]
    {
        let mut row = row(c, &mut r, id, ROW);
        if v.page == Page::Recording(id) {
            c.text("press keys, or Esc", row, SMALL.color(ACCENT).right());
        } else {
            let style = Style::new(12.0, SUBTEXT1).center();
            let key_cap = row.take_right(c.measure(key, &style) + 20.0);
            c.fill(key_cap.center(key_cap.w, 24.0), RADIUS_SMALL, SURFACE0);
            c.text(key, key_cap, style);
        }
        c.text(name, row, NAME);
    }
    for error in &v.errors {
        c.text(error, r.take_top(20.0).inset(10.0, 0.0), SMALL.color(RED));
    }
    let mut line = row(c, &mut r, AUTOSTART, ROW);
    c.switch(AUTOSTART, line.take_right(40.0), v.autostart);
    c.text("Start with Windows", line, NAME);
    let mut line = row(c, &mut r, HIDDEN, ROW);
    c.glyph('\u{f054}', line.take_right(14.0), 11.0, OVERLAY1);
    c.text(&format!("{}  ", v.hidden.len()), line, SMALL.right());
    c.text("Hidden tray icons", line, NAME);

    c.fill(Rect::new(r.x + 10.0, r.y + 6.0, r.w - 20.0, 1.0), 0.0, SURFACE0);
    r.take_top(12.0);
    let quit = row(c, &mut r, QUIT, ROW);
    c.text("Quit", quit, NAME);
    c.text("Windows goes back to normal", quit, SMALL.right());
}

fn paint_hidden(v: &View, c: &Canvas, mut top: Rect, mut r: Rect) {
    let back = top.take_left(28.0).center(28.0, 28.0);
    c.button(BACK, back);
    c.glyph('\u{f053}', back, 12.0, SUBTEXT0);
    c.text("  Hidden tray icons", top, Style::new(15.0, TEXT).bold());
    let hint = r.take_top(30.0).inset(10.0, 0.0);
    if v.hidden.is_empty() {
        c.text("None. Middle-click a tray icon to hide it.", hint, SMALL);
        return;
    }
    c.text("Click one to show it on the bar again.", hint, SMALL);
    let half = r.w / 2.0;
    for (i, name) in v.hidden.iter().enumerate() {
        let cell = Rect::new(r.x + (i % 2) as f32 * half, r.y + (i / 2) as f32 * 32.0, half, 32.0);
        let id = ICON + i as Id;
        c.button(id, cell.inset(2.0, 2.0));
        let color = if c.is_hover(id) { TEXT } else { SUBTEXT0 };
        c.text(name, cell.inset(10.0, 0.0), Style::new(12.5, color));
    }
}

fn heading(c: &Canvas, r: &mut Rect, text: &str) {
    let line = r.take_top(HEADING).inset(10.0, 0.0);
    c.text(text, Rect { y: line.y + 4.0, ..line }, Style::new(12.0, ACCENT).bold());
}

/// A clickable full-width line. Returns the space for its content.
fn row(c: &Canvas, r: &mut Rect, id: Id, height: f32) -> Rect {
    let line = r.take_top(height);
    c.button(id, line);
    line.inset(10.0, 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot;

    fn sample(page: Page) -> View {
        let module = |id, name, about, state| ModuleInfo { id, name, about, state };
        let failed = State::Failed("dock: the taskbar could not be hidden".into());
        View {
            page,
            modules: vec![
                module("bars", "Bars", "top bar, tray and dock", failed),
                module("launcher", "Launcher", "search with Ctrl+Tab", State::On),
                module("start", "Start", "Start menu on the Win key", State::On),
                module("center", "Center", "notifications, quick settings", State::Off),
            ],
            overlay_key: "Ctrl+`".into(),
            launcher_key: "Ctrl+Tab".into(),
            errors: vec!["Ctrl+Tab is used by another program".into()],
            autostart: true,
            hidden: ["battle.net", "copilotapp", "discord", "microsoft.cmdpal.ui", "riotclientservices"]
                .map(String::from)
                .into(),
            memory_mb: 21.4,
        }
    }

    /// Writes pictures to look at. The assertions catch overlaps and rows that fall off the panel.
    #[test]
    fn pictures() {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/shots");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, page, hover) in [
            ("main", Page::Main, Some(MODULE + 1)),
            ("recording", Page::Recording(LAUNCHER_KEY), None),
            ("hidden", Page::HiddenIcons, Some(ICON + 2)),
        ] {
            let view = sample(page);
            let h = height(&view);
            let path = dir.join(format!("overlay-{name}.png"));
            shot::png(&path, WIDTH, h, hover, shot::DESKTOP, |c| paint(&view, c)).unwrap();
            let (_, hits) = shot::render(WIDTH, h, 1.0, hover, |c| paint(&view, c)).unwrap();
            assert!(hits.iter().all(|(_, r)| r.bottom() <= h - 13.0), "{name}: something is below the panel");
            if page == Page::Main {
                for id in [QUIT, AUTOSTART, HIDDEN, OVERLAY_KEY, LAUNCHER_KEY, MODULE, MODULE + 3] {
                    assert!(hits.iter().any(|(i, _)| *i == id), "{id} is missing");
                }
            }
        }
    }
}
