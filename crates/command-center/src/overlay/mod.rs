//! The window behind Ctrl+`: a rail on the left and one page on the right. Modules and Settings are pages of
//! its own; the others belong to modules, which draw them and hear what happens on them.

mod modules;
mod nav;
#[cfg(test)]
mod pictures;
mod rail;
mod settings;
mod view;

use cc_core::{
    Action, Ctx, Event, Hotkey, Id, Input, Kind, Module, Monitor, Page, PageInput, PxRect, Result, Section, State,
    Surface, System, primary,
};
use nav::{Nav, Tab, Told};
use std::time::Duration;
use view::*;

const REFRESH: u32 = 1;
const ESC: u16 = 0x1B;

struct Overlay {
    ctx: Ctx,
    panel: Option<Surface>,
    nav: Nav,
    sub: Sub,
    /// How far the hidden icons are scrolled, in rows. Touchpads move it by parts of one.
    scroll: f32,
    /// The modules' pages as last drawn, which is what a click on the rail means.
    listed: Vec<&'static str>,
    /// Memory as last drawn, in whole megabytes.
    memory: u32,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    Ok(Box::new(Overlay {
        ctx: ctx.clone(),
        panel: None,
        nav: Nav::default(),
        sub: Sub::Main,
        scroll: 0.0,
        listed: Vec::new(),
        memory: 0,
    }))
}

impl Module for Overlay {
    fn event(&mut self, event: Event) {
        match event {
            // Late input for a window that is gone means nothing any more.
            Event::Surface(id, input) if self.panel.as_ref().is_some_and(|p| p.id() == id) => self.input(input),
            Event::Timer(REFRESH) if memory() != self.memory => self.draw(),
            Event::System(System::PagesChanged | System::ModulesChanged) => {
                let told = self.nav.pages_changed(&self.pages());
                self.tell(told);
                self.draw();
            }
            Event::System(System::ConfigChanged) => self.draw(),
            Event::System(System::DisplayChanged) => self.close(),
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        match action {
            Action::Overlay if self.panel.is_some() => self.close(),
            Action::Overlay => self.open(None),
            Action::Page(id) if self.panel.is_some() => self.go(Tab::Page(id)),
            Action::Page(id) => self.open(Some(Tab::Page(id))),
            _ => return false,
        }
        true
    }
}

/// The open page hears `Closed`, and the shortcuts work again, also when the overlay goes in the middle of it.
impl Drop for Overlay {
    fn drop(&mut self) {
        self.close();
    }
}

impl Overlay {
    fn open(&mut self, wanted: Option<Tab>) {
        let Some(monitor) = primary() else { return };
        let (rect, scale) = place(&monitor);
        match self.ctx.surface(Kind::Panel, rect, &Monitor { scale, ..monitor }) {
            Ok(panel) => self.panel = Some(panel),
            Err(e) => return cc_core::log!("overlay: {e}"),
        }
        let told = self.nav.open(wanted, &self.pages());
        self.tell(told);
        self.draw();
        self.ctx.timer(REFRESH, Duration::from_secs(1));
    }

    fn close(&mut self) {
        self.ctx.cancel(REFRESH);
        self.leave_sub();
        self.panel = None;
        let told = self.nav.close();
        self.tell(told);
    }

    fn go(&mut self, tab: Tab) {
        self.leave_sub();
        let told = self.nav.go(tab, &self.pages());
        self.tell(told);
        self.draw();
    }

    fn pages(&self) -> Vec<(&'static str, Section)> {
        self.ctx.pages().iter().map(|p| (p.id, p.section)).collect()
    }

    fn tell(&self, told: Told) {
        for (id, input) in told {
            self.ctx.page_input(id, input);
        }
    }

    fn forward(&self, input: Input) {
        if let Some(id) = self.nav.shown() {
            self.ctx.page_input(id, PageInput::Input(input));
        }
    }

    /// Asked at the time of the key press, as the page may just have changed its mind.
    fn page_keeps_esc(&self) -> bool {
        self.nav.shown().is_some_and(|shown| self.ctx.pages().iter().any(|p| p.id == shown && p.keeps_esc))
    }

    /// Back to the plain Settings page.
    fn leave_sub(&mut self) {
        if let Sub::Recording(_) = self.sub {
            self.ctx.pause_hotkeys(false);
        }
        self.sub = Sub::Main;
        self.scroll = 0.0;
    }

    fn view(&self, pages: &[Page]) -> View {
        let config = self.ctx.config();
        let entry = |p: &Page| Entry {
            section: p.section,
            id: p.id,
            title: p.title.clone(),
            icon: p.icon.clone(),
            mark: p.mark,
        };
        View {
            tab: self.nav.tab(),
            sub: self.sub,
            scroll: self.scroll.round() as usize,
            pages: pages.iter().map(entry).collect(),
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
        let pages = self.ctx.pages();
        let view = self.view(&pages);
        self.listed = pages.iter().map(|p| p.id).collect();
        self.memory = view.memory_mb.round() as u32;
        let open = pages.iter().find(|p| view.tab == Tab::Page(p.id));
        let ctx = &self.ctx;
        if let Some(panel) = &mut self.panel {
            panel.draw(|c| {
                view::paint(&view, c);
                if let Some(page) = open {
                    ctx.paint_page(page, c);
                }
            });
        }
    }

    fn input(&mut self, input: Input) {
        if let Input::Hover(_) = input {
            return self.draw();
        }
        if let Sub::Recording(row) = self.sub {
            return self.record(row, input);
        }
        match input {
            Input::Blur => {
                self.forward(input);
                self.close();
            }
            Input::Key { vk: ESC, .. } if !self.page_keeps_esc() => {
                if self.sub == Sub::Hidden {
                    self.leave_sub();
                    self.draw();
                } else {
                    self.close();
                }
            }
            Input::Click { id, .. } if id >= Page::OVERLAY_IDS => self.click(id),
            Input::Wheel { delta, .. } if self.sub == Sub::Hidden => {
                let most = settings::most_scroll(self.ctx.config().hidden_tray_icons.len());
                self.scroll = (self.scroll - delta).clamp(0.0, most as f32);
                self.draw();
            }
            _ if nav::for_page(&input) => self.forward(input),
            _ => {}
        }
    }

    /// While a new shortcut is being recorded.
    fn record(&mut self, row: Id, input: Input) {
        match input {
            Input::Key { vk: ESC, ctrl: false, alt: false, .. } => self.leave_sub(),
            Input::Key { vk, ctrl, shift, alt } => {
                if let Some(key) = Hotkey::from_press(vk, ctrl, shift, alt) {
                    self.leave_sub();
                    self.ctx.update_config(|c| {
                        let slot = if row == OVERLAY_KEY { &mut c.hotkeys.overlay } else { &mut c.hotkeys.launcher };
                        *slot = key;
                    });
                }
            }
            Input::Blur => return self.close(),
            Input::Click { id, .. } => {
                self.leave_sub();
                // The rail still does what it says; a click on the page only ends the recording.
                if matches!(id, QUIT | MODULES_TAB | SETTINGS_TAB) || (PAGE..MODULE).contains(&id) {
                    return self.click(id);
                }
            }
            _ => return,
        }
        self.draw();
    }

    fn click(&mut self, id: Id) {
        match id {
            QUIT => {
                // Closed first, so the open page hears of it before its module is unloaded.
                self.close();
                return self.ctx.quit();
            }
            MODULES_TAB => return self.go(Tab::Modules),
            SETTINGS_TAB => return self.go(Tab::Settings),
            OVERLAY_KEY | LAUNCHER_KEY => {
                self.sub = Sub::Recording(id);
                self.ctx.pause_hotkeys(true);
            }
            AUTOSTART => self.ctx.update_config(|c| c.start_with_windows = !c.start_with_windows),
            HIDDEN => self.sub = Sub::Hidden,
            BACK => self.leave_sub(),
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
            PAGE.. => {
                if let Some(&page) = self.listed.get((id - PAGE) as usize) {
                    return self.go(Tab::Page(page));
                }
            }
            _ => {}
        }
        self.draw();
    }
}

fn memory() -> u32 {
    crate::windows_bits::private_memory_mb().round() as u32
}

/// Centred on the monitor, with the scale to draw at: the monitor's own, or less if it would not fit.
fn place(monitor: &Monitor) -> (PxRect, f32) {
    let (w, h) = Page::OVERLAY;
    let scale = monitor.scale.min(monitor.work.w as f32 / w).min(monitor.work.h as f32 / h);
    let (w, h) = ((w * scale).round() as i32, (h * scale).round() as i32);
    let (x, y) = (monitor.rect.x + (monitor.rect.w - w) / 2, monitor.rect.y + (monitor.rect.h - h) / 2);
    (PxRect::new(x, y, w, h), scale)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn centred_and_never_bigger_than_the_screen() {
        let monitor = |w, h, scale| {
            let rect = PxRect::new(100, 0, w, h);
            Monitor { handle: 0, rect, work: rect, scale, primary: true }
        };
        assert_eq!(place(&monitor(2560, 1440, 1.5)), (PxRect::new(735, 300, 1290, 840), 1.5));
        let (rect, scale) = place(&monitor(1920, 1080, 2.0));
        assert!(scale < 2.0);
        assert_eq!((rect.h, rect.y), (1080, 0));
        assert!(rect.w <= 1920 && rect.x >= 100);
    }
}
