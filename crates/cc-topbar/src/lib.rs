//! The top bar: media and active window, clock, tray, disks, network, volume and notifications.
//! One bar per monitor, all showing the same apart from the window.
//!
//! Every event changes the state and ends in `refresh`, which works out what each bar should show and
//! draws only the bars where that differs from what they show now.

mod icons;
mod layout;
mod text;
mod tips;
mod tray;
mod volume;
mod windows;

// Public only for `examples/shots.rs`.
#[doc(hidden)]
pub mod disks;
#[doc(hidden)]
pub mod view;
#[doc(hidden)]
pub use icons::Icon;
#[doc(hidden)]
pub use layout::BAR;

use ::windows::Win32::Foundation::{E_FAIL, POINT};
use ::windows::Win32::System::SystemInformation::GetLocalTime;
use ::windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
use cc_core::{
    Action, Button, Ctx, Edge, Event, Id, Image, Input, Kind, Module, Monitor, PxRect, Rect, Result, Surface,
    SurfaceId, System, Tip, log, monitors,
};
use cc_sys::{audio, disks as drives, media, network};
use cc_tray::TrayIcon;
use cc_wins::Win;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::Duration;
use view::*;

/// How often a bar was drawn. Lets `examples/live.rs` check that an idle bar is left alone.
#[doc(hidden)]
pub static DRAWS: AtomicU32 = AtomicU32::new(0);

// Timers.
const FIRST: u32 = 1;
const MINUTE: u32 = 2;
const RESTED: u32 = 3;
const SETTLED: u32 = 4;
const TRAY_READ: u32 = 5;
const SLOW_DISKS: u32 = 6;

const MEDIA_CHARS: usize = 25;
const WINDOW_CHARS: usize = 36;
const ICON_SIZE: f32 = 16.0;
/// Pictures of recently named windows, so switching back does not flicker. About 1 KB each.
const WINDOW_ICONS: usize = 16;

enum Msg {
    Media(Option<media::State>),
    Audio(audio::State),
    Network(network::State),
    Windows,
    Tray,
    WindowIcon(isize, Option<Image>),
    Disks(Vec<drives::Disk>),
    /// From a worker that has nothing to report.
    Done,
}

struct Bar {
    surface: Surface,
    monitor: Monitor,
    /// The window named on this bar.
    window: Option<isize>,
    drawn: Option<View>,
}

struct TopBar {
    ctx: Ctx,
    bars: Vec<Bar>,
    /// False for a moment after loading, until the services have reported for the first time.
    ready: bool,

    media: Option<media::Media>,
    playing: Option<media::State>,
    audio: Option<audio::Audio>,
    level: volume::Level,
    network: Option<network::Network>,
    link: network::State,
    unread: bool,
    long_clock: bool,

    tracker: Option<cc_wins::Tracker>,
    open: Vec<Win>,
    recent: windows::Recent,
    window_icons: Vec<(isize, Icon)>,

    tray: Option<cc_tray::Tray>,
    tray_icons: Vec<TrayIcon>,
    /// Changes come in bursts; one timer gathers them.
    tray_waiting: bool,
    expanded: bool,
    tray_view: Option<Tray>,

    popup: Option<disks::Popup>,
    hover: Option<(SurfaceId, Id)>,
    tip: Option<(Tip, String)>,
}

pub fn load(ctx: &Ctx) -> Result<Box<dyn Module>> {
    let bars = make_bars(ctx);
    if bars.is_empty() {
        return Err(::windows::core::Error::new(E_FAIL, "no window could be made for the top bar"));
    }
    let post = ctx.poster();
    let mut top = TopBar {
        ctx: ctx.clone(),
        bars,
        ready: false,
        media: started("media", media::Media::start(post.callback(Msg::Media))),
        playing: None,
        audio: started("volume", audio::Audio::start(post.callback(Msg::Audio))),
        level: Default::default(),
        network: started("network", network::Network::start(post.callback(Msg::Network))),
        link: Default::default(),
        unread: false,
        long_clock: false,
        tracker: started("active window", cc_wins::Tracker::start(post.callback(|()| Msg::Windows))),
        open: Vec::new(),
        recent: windows::Recent::from_desktop(),
        window_icons: Vec::new(),
        tray: started("tray", cc_tray::Tray::start(post.callback(|()| Msg::Tray))),
        tray_icons: Vec::new(),
        tray_waiting: false,
        expanded: false,
        tray_view: None,
        popup: None,
        hover: None,
        tip: None,
    };
    top.read_windows();
    top.next_minute();
    ctx.once(FIRST, Duration::from_millis(80));
    Ok(Box::new(top))
}

/// A service that does not start only takes its own item off the bar.
fn started<T>(name: &str, service: Result<T>) -> Option<T> {
    service.inspect_err(|e| log!("the top bar has no {name}: {e}")).ok()
}

fn make_bars(ctx: &Ctx) -> Vec<Bar> {
    let bar = |m: Monitor| {
        let height = (BAR * m.scale).round() as i32;
        let mut surface = ctx.surface(Kind::Bar, PxRect { h: height, ..m.rect }, &m)?;
        surface.reserve(Edge::Top);
        Ok(Bar { surface, monitor: m, window: None, drawn: None })
    };
    let made = monitors().into_iter().map(bar);
    made.filter_map(|b: Result<Bar>| b.inspect_err(|e| log!("no bar on one monitor: {e}")).ok()).collect()
}

impl Bar {
    fn show(&mut self, view: View) {
        if self.drawn.as_ref() != Some(&view) {
            self.drawn = Some(view);
            self.draw();
        }
    }

    fn draw(&mut self) {
        if let Some(view) = &self.drawn {
            DRAWS.fetch_add(1, Relaxed);
            self.surface.draw(|c| paint(view, c));
        }
    }

    /// Where an item is on the desktop, stretched to the bottom of the pill, so popups line up.
    fn anchor(&self, id: Id) -> Option<PxRect> {
        let r = self.surface.area(id)?;
        Some(self.surface.to_screen(Rect { y: 0.0, h: BAR - 2.0, ..r }))
    }
}

impl Module for TopBar {
    fn event(&mut self, event: Event) {
        match event {
            Event::Surface(id, input) => self.input(id, input),
            Event::Message(m) => {
                if let Ok(m) = m.downcast::<Msg>() {
                    self.message(*m);
                }
            }
            Event::Timer(id) => self.timer(id),
            Event::System(System::DisplayChanged) => self.rebuild(),
            Event::System(System::Resumed) => {
                self.rebuild();
                self.next_minute();
            }
            Event::System(System::TimeChanged) => self.next_minute(),
            Event::System(System::ConfigChanged) => self.sort_tray(),
            Event::System(System::Unread(n)) => self.unread = n.is_some_and(|n| n > 0),
            Event::System(_) | Event::Page(..) => {}
        }
        self.refresh();
    }
}

impl TopBar {
    fn message(&mut self, message: Msg) {
        match message {
            Msg::Media(state) => self.playing = state,
            Msg::Audio(state) => self.level.report(state),
            Msg::Network(state) => self.link = state,
            Msg::Windows => self.read_windows(),
            Msg::Tray => {
                if !self.tray_waiting {
                    self.tray_waiting = true;
                    self.ctx.once(TRAY_READ, Duration::from_millis(50));
                }
            }
            Msg::WindowIcon(hwnd, image) => self.keep_window_icon(hwnd, image),
            Msg::Disks(list) => {
                self.ctx.cancel(SLOW_DISKS);
                if let Some(popup) = &mut self.popup {
                    popup.show(list);
                }
            }
            Msg::Done => {}
        }
    }

    fn timer(&mut self, id: u32) {
        match id {
            FIRST => self.ready = true,
            MINUTE => self.next_minute(),
            RESTED => self.rested(),
            SETTLED => self.level.settle(),
            TRAY_READ => {
                self.tray_waiting = false;
                self.tray_icons = self.tray.as_ref().map(|t| t.icons()).unwrap_or_default();
                self.sort_tray();
            }
            SLOW_DISKS => {
                if let Some(popup) = &mut self.popup {
                    popup.draw();
                }
            }
            _ => {}
        }
    }

    /// `refresh` reads the time itself, so all it needs is an event just after the minute changes.
    fn next_minute(&self) {
        let wait = text::until_next_minute(&unsafe { GetLocalTime() });
        self.ctx.once(MINUTE, Duration::from_millis(wait));
    }

    /// Makes the bars again, unless the monitors are as they were, which is common.
    fn rebuild(&mut self) {
        let now = monitors();
        let same = |(b, m): (&Bar, &Monitor)| {
            (b.monitor.handle, b.monitor.rect, b.monitor.scale) == (m.handle, m.rect, m.scale)
        };
        if now.is_empty() || (now.len() == self.bars.len() && self.bars.iter().zip(&now).all(same)) {
            return;
        }
        self.unhover();
        self.close_popup();
        // First give the space back, or the new bars would go below the old ones.
        self.bars.clear();
        self.bars = make_bars(&self.ctx);
        // The pictures may have the wrong size now.
        self.window_icons.clear();
        self.tray_view = None;
        self.sort_tray();
        self.read_windows();
    }

    // What the bars show.

    fn refresh(&mut self) {
        if !self.ready {
            return;
        }
        let common = self.common_view();
        for bar in &mut self.bars {
            let window = self.open.iter().find(|w| Some(w.hwnd) == bar.window).map(|w| Window {
                title: text::cut(&w.title, WINDOW_CHARS),
                icon: self.window_icons.iter().find(|i| i.0 == w.hwnd).map(|i| i.1.clone()).unwrap_or_default(),
            });
            bar.show(View { window, ..common.clone() });
        }
        self.refresh_tip();
    }

    fn common_view(&self) -> View {
        View {
            media: self.playing.as_ref().map(|m| Media {
                title: text::cut(&m.title, MEDIA_CHARS),
                playing: m.playing,
                can_prev: m.can_prev,
                can_next: m.can_next,
            }),
            window: None,
            clock: text::clock(&unsafe { GetLocalTime() }, self.long_clock),
            tray: self.tray_view.clone(),
            disks: self.popup.is_some(),
            network: self.network.as_ref().map(|_| Sign::network(&self.link)),
            volume: self.audio.as_ref().map(|_| self.level.view()),
            unread: self.unread,
        }
    }

    /// Pictures are made for the densest monitor.
    fn icon_px(&self) -> u32 {
        let scale = self.bars.iter().map(|b| b.monitor.scale).fold(1.0, f32::max);
        (ICON_SIZE * scale).round() as u32
    }

    fn sort_tray(&mut self) {
        let hidden = self.ctx.config().hidden_tray_icons.clone();
        tray::sort(&mut self.tray_icons, &hidden);
        let before = self.tray_view.as_ref();
        self.tray_view = tray::view(&self.tray_icons, &hidden, self.expanded, self.icon_px(), before);
    }

    fn read_windows(&mut self) {
        let Some(tracker) = &self.tracker else { return };
        self.open = tracker.windows();
        self.recent.update(&self.open, tracker.active());
        let px = self.icon_px();
        for bar in &mut self.bars {
            let window = self.recent.on(bar.monitor.handle, &self.open);
            let before = std::mem::replace(&mut bar.window, window.map(|w| w.hwnd));
            if let Some(w) = window
                && before != Some(w.hwnd)
            {
                let (hwnd, aumid) = (w.hwnd, w.aumid.clone());
                self.ctx.worker(move || Msg::WindowIcon(hwnd, windows::icon(hwnd, aumid, px)));
            }
        }
    }

    fn keep_window_icon(&mut self, hwnd: isize, image: Option<Image>) {
        let old = self.window_icons.iter().position(|i| i.0 == hwnd).map(|i| self.window_icons.remove(i).1);
        let Some(image) = image else { return };
        let icon = old.filter(|o| o.is_from(&image)).unwrap_or_else(|| Icon::new(&image, self.icon_px()));
        self.window_icons.insert(0, (hwnd, icon));
        self.window_icons.truncate(WINDOW_ICONS);
    }

    // What the user does.

    fn input(&mut self, surface: SurfaceId, input: Input) {
        if self.popup.as_ref().is_some_and(|p| p.id() == surface) {
            return self.popup_input(input);
        }
        let Some(bar) = self.bars.iter_mut().find(|b| b.surface.id() == surface) else { return };
        match input {
            Input::Hover(id) => {
                bar.draw();
                self.unhover();
                if let Some(id) = id {
                    self.hover = Some((surface, id));
                    self.ctx.once(RESTED, Duration::from_millis(500));
                }
            }
            Input::Wheel { id: Some(VOLUME), delta } => self.wheel(delta),
            Input::Click { id, button, double, .. } => {
                self.close_tip();
                // The bar never takes the focus, so the popup does not notice clicks on it.
                let had_popup = self.close_popup();
                match (id, button) {
                    (TRAY.., _) => self.click_tray(surface, id, button, double),
                    (VOLUME, Button::Middle) => self.mute(),
                    (DISKS, Button::Left) if had_popup => {}
                    (DISKS, Button::Left) => self.open_popup(surface),
                    (_, Button::Left) => self.click(id),
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn click(&mut self, id: Id) {
        match (id, &self.media) {
            (PREV, Some(media)) => media.prev(),
            (PLAY, Some(media)) => media.toggle(),
            (NEXT, Some(media)) => media.next(),
            (CLOCK, _) => self.long_clock = !self.long_clock,
            (CHEVRON, _) => {
                self.expanded = !self.expanded;
                self.sort_tray();
            }
            (NETWORK | VOLUME, _) => self.ctx.act(Action::QuickSettings),
            (BELL, _) => self.ctx.act(Action::Notifications),
            _ => {}
        }
    }

    fn click_tray(&mut self, surface: SurfaceId, id: Id, button: Button, double: bool) {
        let Some(icon) = self.tray_icon(surface, id) else { return };
        let (key, exe) = (icon.key, icon.exe.clone());
        let button = match button {
            Button::Middle => return self.ctx.update_config(|c| tray::toggle(&mut c.hidden_tray_icons, &exe)),
            Button::Right => cc_tray::Button::Right,
            Button::Left if double => cc_tray::Button::DoubleLeft,
            Button::Left => cc_tray::Button::Left,
        };
        if let Some(tray) = &self.tray {
            tray.click(key, button, cursor());
        }
    }

    /// Goes by what is drawn, which is what the user points at. The list may be newer.
    fn tray_icon(&self, surface: SurfaceId, id: Id) -> Option<&TrayIcon> {
        let bar = self.bars.iter().find(|b| b.surface.id() == surface)?;
        let item = bar.drawn.as_ref()?.tray.as_ref()?.icons.get(id.checked_sub(TRAY)? as usize)?;
        self.tray_icons.iter().find(|i| i.key == item.key)
    }

    fn wheel(&mut self, delta: f32) {
        self.close_tip();
        if let (Some((volume, muted)), Some(audio)) = (self.level.wheel(delta), &self.audio) {
            audio.set_volume(volume);
            audio.set_muted(muted);
            self.ctx.once(SETTLED, Duration::from_millis(900));
        }
    }

    fn mute(&mut self) {
        if let (Some(muted), Some(audio)) = (self.level.mute(), &self.audio) {
            audio.set_muted(muted);
            self.ctx.once(SETTLED, Duration::from_millis(900));
        }
    }

    // The popup with the drives.

    fn open_popup(&mut self, surface: SurfaceId) {
        let Some(bar) = self.bars.iter().find(|b| b.surface.id() == surface) else { return };
        let Some(anchor) = bar.anchor(DISKS) else { return };
        match disks::Popup::new(&self.ctx, &bar.monitor, anchor) {
            Ok(popup) => self.popup = Some(popup),
            Err(e) => return log!("no disk popup: {e}"),
        }
        // Usually the answer comes first. A sleeping disk takes seconds.
        self.ctx.once(SLOW_DISKS, Duration::from_millis(150));
        self.ctx.worker(|| Msg::Disks(drives::list()));
    }

    fn close_popup(&mut self) -> bool {
        self.ctx.cancel(SLOW_DISKS);
        self.popup.take().is_some()
    }

    fn popup_input(&mut self, input: Input) {
        let Some(popup) = &mut self.popup else { return };
        match popup.input(&input) {
            disks::Outcome::Open => {}
            disks::Outcome::Closed => _ = self.close_popup(),
            disks::Outcome::Picked(root) => {
                self.close_popup();
                self.ctx.worker(move || {
                    if let Err(e) = std::process::Command::new("explorer.exe").arg(&root).spawn() {
                        log!("cannot open {root}: {e}");
                    }
                    Msg::Done
                });
            }
        }
    }
}

fn cursor() -> POINT {
    let mut at = POINT::default();
    let _ = unsafe { GetCursorPos(&mut at) };
    at
}
