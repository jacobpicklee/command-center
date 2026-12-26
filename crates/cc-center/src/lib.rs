//! Our own notification center (Win+N) and quick settings (Win+A).
//!
//! It also has the Monitors page in the overlay, see `screens`. The widget in `gauges` is a part of its own.
//!
//! While closed it keeps the shortcuts, the notification list and do not disturb. Sound, network and
//! Bluetooth are only watched, and monitors only asked, while quick settings is open. Dropping the module gives both shortcuts
//! back to Windows.

// Public for `examples/shots.rs`.
#[doc(hidden)]
pub mod calendar;
#[doc(hidden)]
pub mod gauges;
#[doc(hidden)]
pub mod inbox;
#[doc(hidden)]
pub mod locale;
#[doc(hidden)]
pub mod notes;
#[doc(hidden)]
pub mod quick;
#[doc(hidden)]
pub mod screens;

use calendar::Month;
use cc_core::{
    Action, Button, Canvas, Ctx, Event, Id, Input, Kind, Module, Monitor, PxRect, Result, Surface, System, at_cursor,
    log,
};
use cc_notify::{Access, Note, Notifications, dnd};
use cc_shell::keys::{self, Claim, Combo};
use cc_sys::{audio, bluetooth, network};
use std::time::{Duration, Instant, SystemTime};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, w};

/// Logical pixels.
pub const WIDTH: f32 = 380.0;
/// Space between the edge of the panel and its content.
const PAD: f32 = 14.0;
/// Between the panel and the edges of the space other bars leave free; sideways as far as the top bar's pills.
const GAP_Y: f32 = 6.0;
const GAP_X: f32 = 12.0;

/// Timer: ages, the date, and notifications that could not be closed.
const REFRESH: u32 = 1;
/// Timer: the user stopped moving the slider.
const SETTLED: u32 = 2;

const WHEEL: f32 = 60.0;

enum Msg {
    Key(Combo),
    Notes(Vec<notes::Item>),
    Dnd(bool),
    Audio(audio::State),
    Network(network::State),
    Bluetooth(Option<bool>),
    Screens(screens::Msg),
    /// Settings is on its way to the front.
    LeftForSettings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Which {
    Inbox,
    Quick,
}

enum Page {
    Inbox(Box<inbox::View>),
    Quick(Services),
}

/// Each one is missing if it could not be started.
struct Services {
    audio: Option<audio::Audio>,
    bluetooth: Option<bluetooth::Bluetooth>,
    _network: Option<network::Network>,
}

struct Panel {
    surface: Surface,
    monitor: Monitor,
    page: Page,
}

struct Center {
    // First, so the shortcuts go back to Windows before anything else is taken down.
    _claim: Claim,
    ctx: Ctx,
    panel: Option<Panel>,
    notifications: Notifications,
    _dnd: Option<dnd::Watch>,
    store: notes::Store,
    quick: quick::View,
    screens: screens::Screens,
    /// The volume the user just chose. Until `SETTLED`, older values reported by Windows are not shown.
    held: Option<f32>,
    /// Opening this notification closes the panel, once Windows says it is gone.
    opening: Option<u32>,
    /// What was last broadcast.
    unread: Option<Option<u32>>,
    only: Option<&'static str>,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    load_only(ctx, None)
}

/// For tests on a PC in use: with `only`, the notifications of every other sender are never shown or touched.
#[doc(hidden)]
pub fn load_only(ctx: &Ctx, only: Option<&'static str>) -> Result<Box<dyn Module>> {
    let claim = keys::claim(&[Combo::WinN, Combo::WinA], ctx.poster().callback(Msg::Key))?;
    let notifications = Notifications::start(ctx.poster().callback(move |mut list: Vec<Note>| {
        if let Some(only) = only {
            list.retain(|n| n.aumid == only);
        }
        Msg::Notes(notes::shorten(list))
    }))?;
    let dnd = dnd::watch(ctx.poster().callback(Msg::Dnd)).inspect_err(|e| log!("no do not disturb: {e}")).ok();
    Ok(Box::new(Center {
        _claim: claim,
        ctx: ctx.clone(),
        panel: None,
        notifications,
        _dnd: dnd,
        store: notes::Store::default(),
        quick: quick::View::default(),
        screens: screens::Screens::new(ctx),
        held: None,
        opening: None,
        unread: None,
        only,
    }))
}

impl Drop for Center {
    fn drop(&mut self) {
        self.ctx.broadcast(System::Unread(None));
    }
}

impl Module for Center {
    fn event(&mut self, event: Event) {
        match event {
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    self.message(*m);
                }
            }
            Event::Surface(id, input) => {
                if self.screens.surface(id, &input) {
                    return self.draw_quick();
                }
                // A panel that was just replaced may still have events waiting.
                if self.panel.as_ref().is_some_and(|p| p.surface.id() == id) {
                    self.input(input);
                }
            }
            Event::Timer(REFRESH) => {
                self.store.expire(Instant::now());
                self.list_changed();
            }
            Event::Timer(screens::TICK) => self.screens.tick(),
            Event::Timer(SETTLED) => {
                self.held = None;
                if let Some(audio) = self.audio() {
                    self.quick.audio = Some(audio.state());
                }
                self.draw();
            }
            Event::System(System::DisplayChanged) => {
                self.close();
                self.screens.displays_changed();
            }
            Event::Page(screens::PAGE, input) => {
                if let Some(page) = self.screens.page(input) {
                    self.open_settings(page);
                }
            }
            // A bar that was just loaded has not heard the count yet.
            Event::System(System::ModulesChanged) => {
                if let Some(unread) = self.unread {
                    self.ctx.broadcast(System::Unread(unread));
                }
            }
            _ => {}
        }
    }

    fn action(&mut self, action: Action) -> bool {
        match action {
            Action::Notifications => self.toggle(Which::Inbox),
            Action::QuickSettings => self.toggle(Which::Quick),
            _ => false,
        }
    }
}

impl Center {
    fn message(&mut self, message: Msg) {
        match message {
            Msg::Key(combo) => {
                let which = if combo == Combo::WinA { Which::Quick } else { Which::Inbox };
                if !self.toggle(which) {
                    keys::send_native(combo);
                }
            }
            Msg::Notes(list) => {
                self.store.update(list);
                if self.opening.is_some_and(|id| self.store.shown().all(|i| i.id != id)) {
                    self.close();
                }
                self.list_changed();
            }
            Msg::Dnd(on) => {
                self.quick.dnd = Some(on);
                if let Some(Panel { page: Page::Inbox(view), .. }) = &mut self.panel {
                    view.dnd = Some(on);
                }
                self.draw();
            }
            Msg::Audio(mut state) => {
                if let Some(volume) = self.held {
                    (state.volume, state.muted) = (volume, false);
                }
                self.quick.audio = Some(state);
                self.draw_quick();
            }
            Msg::Network(state) => {
                self.quick.network = Some(state);
                self.draw_quick();
            }
            Msg::Bluetooth(state) => {
                self.quick.bluetooth = Some(state);
                self.draw_quick();
            }
            Msg::Screens(news) => {
                self.screens.message(news);
                self.draw_quick();
            }
            Msg::LeftForSettings => self.close(),
        }
    }

    /// Opens a page, or closes it if it is the one that shows. False if that failed.
    fn toggle(&mut self, which: Which) -> bool {
        let showing = self.panel.as_ref().map(|p| match p.page {
            Page::Inbox(_) => Which::Inbox,
            Page::Quick(_) => Which::Quick,
        });
        if showing == Some(which) {
            self.close();
            return true;
        }
        let Some(monitor) = at_cursor() else { return false };
        let surface = match self.ctx.surface(Kind::Panel, place(&monitor, 1.0), &monitor) {
            Ok(surface) => surface,
            Err(e) => {
                log!("no panel: {e}");
                return false;
            }
        };
        // Goes only once the new panel has the keyboard. Windows would hand it to another program in between,
        // and the new panel would take that for a click elsewhere.
        let old = self.panel.take();
        self.close();
        let page = match which {
            Which::Inbox => {
                self.store.expire(Instant::now());
                self.notifications.refresh();
                self.ctx.timer(REFRESH, Duration::from_secs(30));
                Page::Inbox(Box::new(self.inbox()))
            }
            Which::Quick => {
                self.screens.quick(true);
                Page::Quick(self.services())
            }
        };
        self.panel = Some(Panel { surface, monitor, page });
        self.draw();
        drop(old);
        self.count();
        true
    }

    fn close(&mut self) {
        self.ctx.cancel(REFRESH);
        self.ctx.cancel(SETTLED);
        self.held = None;
        self.opening = None;
        self.panel = None;
        self.screens.quick(false);
    }

    fn inbox(&self) -> inbox::View {
        let names = locale::Names::read();
        let today = locale::today();
        inbox::View {
            access: self.notifications.access(),
            dnd: self.quick.dnd,
            rows: inbox::rows(self.store.shown(), SystemTime::now(), &names),
            scroll: 0.0,
            month: Month::of(today),
            today,
            names,
        }
    }

    fn services(&self) -> Services {
        fn started<T>(what: &str, service: Result<T>) -> Option<T> {
            service.inspect_err(|e| log!("no {what}: {e}")).ok()
        }
        let poster = self.ctx.poster();
        Services {
            audio: started("sound", audio::Audio::start(poster.callback(Msg::Audio))),
            bluetooth: started("Bluetooth", bluetooth::Bluetooth::start(poster.callback(Msg::Bluetooth))),
            _network: started("network", network::Network::start(poster.callback(Msg::Network))),
        }
    }

    /// After the list, the access to it, or the time changed.
    fn list_changed(&mut self) {
        self.count();
        if let Some(Panel { page: Page::Inbox(view), .. }) = &mut self.panel {
            let today = locale::today();
            if view.month == Month::of(view.today) {
                view.month = Month::of(today);
            }
            view.today = today;
            view.access = self.notifications.access();
            view.rows = inbox::rows(self.store.shown(), SystemTime::now(), &view.names);
            self.draw();
        }
    }

    /// Tells the other modules how many notifications there are, if that is news.
    fn count(&mut self) {
        let count = self.store.count() as u32;
        let unread = match self.notifications.access() {
            Access::Pending => return,
            Access::Denied => None,
            Access::Failed if count == 0 => None,
            Access::Allowed | Access::Failed => Some(count),
        };
        if self.unread.replace(unread) != Some(unread) {
            self.ctx.broadcast(System::Unread(unread));
        }
    }

    fn draw(&mut self) {
        let Some(Panel { surface, monitor, page }) = &mut self.panel else { return };
        let mut show = |height: f32, paint: &dyn Fn(&Canvas)| {
            surface.set_rect(place(monitor, height));
            surface.draw(paint);
        };
        match page {
            Page::Inbox(view) => {
                let height = inbox::height(view);
                let panel = place(monitor, height).h as f32 / monitor.scale;
                // On whole pixels, so the edges of the cards stay sharp.
                view.scroll = view.scroll.round().clamp(0.0, inbox::max_scroll(view, panel).ceil());
                show(height, &|c| inbox::paint(view, c));
            }
            Page::Quick(_) => {
                self.quick.screens = self.screens.bright();
                show(quick::height(&self.quick), &|c| quick::paint(&self.quick, c));
            }
        }
    }

    fn draw_quick(&mut self) {
        if matches!(self.panel, Some(Panel { page: Page::Quick(_), .. })) {
            self.draw();
        }
    }

    fn audio(&self) -> Option<&audio::Audio> {
        match &self.panel {
            Some(Panel { page: Page::Quick(services), .. }) => services.audio.as_ref(),
            _ => None,
        }
    }

    fn input(&mut self, input: Input) {
        match input {
            Input::Blur | Input::Key { vk: 0x1B, .. } => return self.close(),
            Input::Key { vk, .. } => self.key(vk),
            Input::Wheel { id, delta } => match &mut self.panel {
                Some(Panel { page: Page::Inbox(view), .. }) => view.scroll -= delta * WHEEL,
                _ if id.is_some_and(is_bright) => {
                    self.set_bright(id.unwrap_or_default(), |now| now + delta * 0.02);
                    self.screens.let_go();
                }
                _ => self.change_volume(delta * 0.02),
            },
            Input::Down { id: Some(quick::SLIDER), button: Button::Left, x, .. }
            | Input::Drag { id: quick::SLIDER, x, .. } => self.slide(x),
            Input::Down { id: Some(id), button: Button::Left, x, .. } if is_bright(id) => {
                self.screens.let_go();
                self.slide_bright(id, x);
            }
            Input::Drag { id, x, .. } if is_bright(id) => self.slide_bright(id, x),
            Input::Dropped { .. } => self.screens.let_go(),
            Input::Click { id, button: Button::Left, .. } => self.click(id),
            Input::Hover(_) | Input::Down { .. } => {}
            _ => return,
        }
        self.draw();
    }

    fn key(&mut self, vk: u16) {
        const PAGE_UP: u16 = 0x21;
        const PAGE_DOWN: u16 = 0x22;
        const LEFT: u16 = 0x25;
        const UP: u16 = 0x26;
        const RIGHT: u16 = 0x27;
        const DOWN: u16 = 0x28;
        match &mut self.panel {
            Some(Panel { page: Page::Inbox(view), surface, .. }) => {
                let page = inbox::list_room(view, surface.size().1) * 0.9;
                match vk {
                    LEFT => view.month = view.month.plus(-1),
                    RIGHT => view.month = view.month.plus(1),
                    UP => view.scroll -= WHEEL,
                    DOWN => view.scroll += WHEEL,
                    PAGE_UP => view.scroll -= page,
                    PAGE_DOWN => view.scroll += page,
                    _ => {}
                }
            }
            _ => match vk {
                LEFT | DOWN => self.change_volume(-0.02),
                RIGHT | UP => self.change_volume(0.02),
                _ => {}
            },
        }
    }

    fn click(&mut self, id: Id) {
        match &mut self.panel {
            Some(Panel { page: Page::Inbox(view), .. }) => match id {
                inbox::DND => self.toggle_dnd(),
                inbox::CLEAR => self.clear(),
                inbox::PRIVACY => self.open_settings("ms-settings:privacy-notifications"),
                inbox::RETRY => self.notifications.refresh(),
                calendar::PREVIOUS => view.month = view.month.plus(-1),
                calendar::NEXT => view.month = view.month.plus(1),
                calendar::THIS_MONTH => view.month = Month::of(view.today),
                inbox::CARD.. => {
                    // Gone already if its card was still on the screen when Windows removed it.
                    let Some(note) = self.store.id_of((id - inbox::CARD) / 2) else { return };
                    if (id - inbox::CARD) % 2 == 1 {
                        self.notifications.remove(note);
                        self.store.close(&[note], Instant::now());
                        self.list_changed();
                    } else {
                        // The panel stays until the app is there: only the program in front may bring
                        // another one to the front.
                        self.opening = Some(note);
                        self.notifications.activate(note);
                    }
                }
                _ => {}
            },
            Some(Panel { page: Page::Quick(services), .. }) => match id {
                quick::DND => self.toggle_dnd(),
                quick::BLUETOOTH => {
                    if let (Some(bluetooth), Some(Some(on))) = (&services.bluetooth, self.quick.bluetooth) {
                        bluetooth.set(!on);
                    }
                }
                quick::NETWORK => self.open_settings("ms-settings:network"),
                quick::SETTINGS => self.open_settings("ms-settings:"),
                quick::MUTE => {
                    if let (Some(audio), Some(state)) = (&services.audio, &self.quick.audio) {
                        audio.set_muted(!state.muted);
                    }
                }
                quick::MONITORS => self.screens.open(),
                quick::BRING_BACK..quick::DEVICE => self.screens.bring_back((id - quick::BRING_BACK) as usize),
                quick::DEVICE.. => {
                    let state = self.quick.audio.as_ref();
                    let device = state.and_then(|s| s.devices.get((id - quick::DEVICE) as usize));
                    if let (Some(audio), Some(device)) = (&services.audio, device) {
                        audio.set_default(&device.id);
                    }
                }
                _ => {}
            },
            None => {}
        }
    }

    fn clear(&mut self) {
        let ids: Vec<u32> = self.store.shown().map(|i| i.id).collect();
        if self.only.is_some() {
            ids.iter().for_each(|&id| self.notifications.remove(id));
        } else {
            self.notifications.clear();
        }
        self.store.close(&ids, Instant::now());
        self.list_changed();
    }

    /// The switch moves once Windows reports the change.
    fn toggle_dnd(&self) {
        if let Some(on) = self.quick.dnd
            && let Err(e) = dnd::set(!on)
        {
            log!("do not disturb: {e}");
        }
    }

    fn open_settings(&self, page: &'static str) {
        self.ctx.worker(move || {
            unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(page), None, None, SW_SHOWNORMAL) };
            Msg::LeftForSettings
        });
    }

    fn slide(&mut self, x: f32) {
        if let Some(track) = self.panel.as_ref().and_then(|p| p.surface.area(quick::SLIDER)) {
            self.set_volume(Canvas::slider_value(track, x));
        }
    }

    fn slide_bright(&mut self, id: Id, x: f32) {
        if let Some(track) = self.panel.as_ref().and_then(|p| p.surface.area(id)) {
            self.set_bright(id, |_| Canvas::slider_value(track, x));
        }
    }

    /// `to` gets the brightness as it is.
    fn set_bright(&mut self, id: Id, to: impl Fn(f32) -> f32) {
        if id == quick::BRIGHT_ALL {
            if let Some(now) = quick::all_screens(&self.quick) {
                self.screens.set_all(to(now));
            }
        } else {
            let place = (id - quick::BRIGHT) as usize;
            if let Some(now) = self.quick.screens.get(place).and_then(|s| s.level) {
                self.screens.set_bright(place, to(now));
            }
        }
    }

    fn change_volume(&mut self, by: f32) {
        if let Some(state) = &self.quick.audio {
            self.set_volume(state.volume + by);
        }
    }

    /// Shows the new volume at once, in whole percent, and lets Windows follow.
    fn set_volume(&mut self, volume: f32) {
        let volume = (volume.clamp(0.0, 1.0) * 100.0).round() / 100.0;
        let Some(Panel { page: Page::Quick(Services { audio: Some(audio), .. }), .. }) = &self.panel else { return };
        let Some(state) = &mut self.quick.audio else { return };
        if state.devices.is_empty() {
            return;
        }
        // As in Windows, moving the slider ends mute.
        if state.muted {
            audio.set_muted(false);
        }
        if self.held != Some(volume) {
            audio.set_volume(volume);
        }
        (state.volume, state.muted) = (volume, false);
        self.held = Some(volume);
        self.ctx.once(SETTLED, Duration::from_millis(400));
    }
}

/// One of the brightness sliders.
fn is_bright(id: Id) -> bool {
    (quick::BRIGHT_ALL..quick::BRING_BACK).contains(&id)
}

/// Top right in the space other bars leave free, and never taller than that.
fn place(monitor: &Monitor, height: f32) -> PxRect {
    let px = |v: f32| (v * monitor.scale).round() as i32;
    let work = monitor.work;
    let w = px(WIDTH);
    let h = ((height * monitor.scale).ceil() as i32).min(work.h - 2 * px(GAP_Y)).max(1);
    PxRect::new(work.right() - px(GAP_X) - w, work.y + px(GAP_Y), w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_panel_stays_in_the_work_area() {
        let rect = PxRect::new(-1080, 0, 1080, 1920);
        let work = PxRect::new(-1080, 46, 1080, 1826);
        let mut monitor = Monitor { handle: 0, rect, work, scale: 1.0, primary: false };
        assert_eq!(place(&monitor, 500.0), PxRect::new(-392, 52, 380, 500));
        assert_eq!(place(&monitor, 5000.0).bottom(), work.bottom() - 6);
        monitor.scale = 1.5;
        assert_eq!(place(&monitor, 500.0), PxRect::new(-18 - 570, 55, 570, 750));
        monitor.work.h = 4;
        assert_eq!(place(&monitor, 500.0).h, 1);
    }
}
