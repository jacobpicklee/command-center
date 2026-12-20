//! What one bar shows, and how it is drawn. A bar is drawn again only when its `View` differs from the last.

use crate::icons::Icon;
use crate::layout::{self, Layout, Wanted, layout};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};
use cc_sys::network;

pub const PREV: Id = 1;
pub const PLAY: Id = 2;
pub const NEXT: Id = 3;
pub const MEDIA: Id = 4;
pub const WINDOW: Id = 5;
pub const CLOCK: Id = 6;
pub const CHEVRON: Id = 7;
pub const DISKS: Id = 8;
pub const NETWORK: Id = 9;
pub const VOLUME: Id = 10;
pub const BELL: Id = 11;
/// Plus the index into `Tray::icons`.
pub const TRAY: Id = 100;

#[derive(Clone, Default, PartialEq)]
pub struct View {
    pub media: Option<Media>,
    pub window: Option<Window>,
    pub clock: String,
    pub tray: Option<Tray>,
    /// The popup is open.
    pub disks: bool,
    pub network: Option<Sign>,
    pub volume: Option<Volume>,
    pub unread: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    pub title: String,
    pub playing: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

#[derive(Clone, PartialEq)]
pub struct Window {
    pub title: String,
    pub icon: Icon,
}

#[derive(Clone, PartialEq)]
pub struct Tray {
    /// Some icons are hidden, so there is something to expand.
    pub chevron: bool,
    pub expanded: bool,
    pub icons: Vec<TrayItem>,
}

#[derive(Clone, PartialEq)]
pub struct TrayItem {
    pub key: u64,
    pub icon: Icon,
    pub hidden: bool,
}

/// An icon whose shape and colour carry the state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sign {
    pub glyph: char,
    pub color: Color,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub sign: Sign,
    /// Shown in place of the icon while the wheel turns.
    pub percent: Option<u32>,
}

impl Sign {
    pub fn network(state: &network::State) -> Sign {
        let glyph = match &state.link {
            network::Link::None => '\u{f0319}',
            network::Link::Ethernet => '\u{f0200}',
            network::Link::Wifi { bars, .. } => match bars {
                0 => '\u{f092f}',
                1 => '\u{f091f}',
                2 => '\u{f0922}',
                3 => '\u{f0925}',
                _ => '\u{f0928}',
            },
        };
        let color = match (&state.link, state.internet) {
            (network::Link::None, _) => RED,
            (_, false) => YELLOW,
            _ => TEAL,
        };
        Sign { glyph, color }
    }

    /// `level` is 0 to 1.
    pub fn volume(level: f32, muted: bool, device: bool) -> Sign {
        if muted || !device {
            return Sign { glyph: '\u{eee8}', color: OVERLAY1 };
        }
        let glyph = match (level * 100.0).round() as u32 {
            0..=10 => '\u{f026}',
            11..=60 => '\u{f027}',
            _ => '\u{f028}',
        };
        Sign { glyph, color: TEAL }
    }
}

const TITLE: Style = Style::new(14.0, TEXT);

impl View {
    pub fn layout(&self, width: f32, measure: impl Fn(&str, &Style) -> f32) -> Layout {
        let tray = self.tray.as_ref();
        let wanted = Wanted {
            media: self.media.as_ref().map(|m| measure(&m.title, &TITLE)),
            window: self.window.as_ref().map(|w| measure(&w.title, &TITLE)),
            clock: measure(&self.clock, &TITLE),
            chevron: tray.is_some_and(|t| t.chevron),
            tray_icons: tray.map_or(0, |t| t.icons.len()),
            status_items: 2 + usize::from(self.network.is_some()) + usize::from(self.volume.is_some()),
        };
        layout(width, &wanted)
    }
}

pub fn paint(v: &View, c: &Canvas) {
    let l = v.layout(c.bounds().w, |text, style| c.measure(text, style));

    if let (Some(media), Some(pill)) = (&v.media, l.media) {
        paint_media(media, c, pill);
    }
    if let (Some(window), Some(pill)) = (&v.window, l.window) {
        fill(c, pill);
        c.hit(WINDOW, pill);
        let mut r = pill.inset(layout::TEXT_PAD, 0.0);
        let icon = r.take_left(layout::WINDOW_ICON);
        paint_icon(c, &window.icon, Rect { w: 16.0, ..icon }, 1.0);
        c.text(&window.title, r, TITLE);
    }

    fill(c, l.clock);
    c.button(CLOCK, l.clock.inset(layout::PAD, layout::PAD));
    c.text(&v.clock, l.clock, TITLE.center());

    if let (Some(tray), Some(pill)) = (&v.tray, l.tray) {
        paint_tray(tray, c, pill, l.tray_icons);
    }
    paint_status(v, c, l.status);
}

fn fill(c: &Canvas, pill: Rect) {
    c.fill(pill, RADIUS, BASE);
}

fn paint_icon(c: &Canvas, icon: &Icon, cell: Rect, opacity: f32) {
    if let Some(bitmap) = &icon.bitmap {
        c.bitmap(bitmap, cell.center(16.0, 16.0), opacity);
    }
}

fn paint_media(m: &Media, c: &Canvas, pill: Rect) {
    fill(c, pill);
    let mut r = pill.inset(layout::PAD, 0.0);
    let play = if m.playing { '\u{f04c}' } else { '\u{f04b}' };
    for (id, glyph, works) in [(PREV, '\u{f048}', m.can_prev), (PLAY, play, true), (NEXT, '\u{f051}', m.can_next)] {
        let cell = r.take_left(layout::MEDIA_BUTTON).center(24.0, 24.0);
        if works {
            c.hit(id, cell);
        }
        if id == PLAY {
            c.fill(cell, 12.0, SURFACE0);
        }
        let color = match (works, c.is_hover(id)) {
            (false, _) => SURFACE2,
            (true, true) => ACCENT,
            (true, false) => SUBTEXT0,
        };
        c.glyph(glyph, cell, 12.0, color);
    }
    r.take_left(layout::PAD);
    if r.w > layout::TEXT_PAD {
        r.take_right(layout::TEXT_PAD - layout::PAD);
        c.hit(MEDIA, r);
        c.text(&m.title, r, TITLE);
    }
}

fn paint_tray(t: &Tray, c: &Canvas, pill: Rect, shown: usize) {
    fill(c, pill);
    let mut r = pill.inset(layout::PAD, layout::PAD);
    if t.chevron {
        let cell = r.take_left(layout::TRAY_CELL);
        c.button(CHEVRON, cell);
        let glyph = if t.expanded { '\u{f054}' } else { '\u{f053}' };
        c.glyph(glyph, cell, 10.0, if c.is_hover(CHEVRON) { TEXT } else { OVERLAY1 });
    }
    for (i, item) in t.icons.iter().enumerate().skip(t.icons.len().saturating_sub(shown)) {
        let cell = r.take_left(layout::TRAY_CELL);
        let id = TRAY + i as Id;
        c.button(id, cell);
        paint_icon(c, &item.icon, cell, if item.hidden && !c.is_hover(id) { 0.5 } else { 1.0 });
    }
}

fn paint_status(v: &View, c: &Canvas, pill: Rect) {
    fill(c, pill);
    let mut r = pill.inset(layout::PAD, layout::PAD);
    let mut cell = |id: Id| {
        let cell = r.take_left(layout::STATUS_CELL);
        c.button(id, cell);
        cell
    };
    let disks = cell(DISKS);
    if v.disks {
        c.fill(disks, RADIUS_SMALL, SURFACE0);
    }
    c.glyph('\u{f0c7}', disks, 16.0, SUBTEXT0);
    if let Some(sign) = v.network {
        c.glyph(sign.glyph, cell(NETWORK), 16.0, sign.color);
    }
    if let Some(volume) = v.volume {
        let cell = cell(VOLUME);
        match volume.percent {
            Some(percent) => c.text(&percent.to_string(), cell, Style::new(12.0, volume.sign.color).bold().center()),
            None => c.glyph(volume.sign.glyph, cell, 16.0, volume.sign.color),
        }
    }
    c.glyph('\u{f476}', cell(BELL), 16.0, if v.unread { ACCENT } else { SUBTEXT0 });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::BAR;
    use cc_core::shot;

    fn full() -> View {
        let item = |key, hidden| TrayItem { key, icon: Icon::default(), hidden };
        View {
            media: Some(Media { title: "A song".into(), playing: true, can_prev: false, can_next: true }),
            window: Some(Window { title: "A window".into(), icon: Icon::default() }),
            clock: "Dec 20, 03:45".into(),
            tray: Some(Tray { chevron: true, expanded: true, icons: vec![item(5, true), item(9, false)] }),
            disks: false,
            network: Some(Sign::network(&network::State::default())),
            volume: Some(Volume { sign: Sign::volume(0.5, false, true), percent: None }),
            unread: false,
        }
    }

    #[test]
    fn clickable_areas() {
        let ids = |v: &View| -> Vec<Id> {
            let (_, hits) = shot::render(1920.0, BAR, 1.0, None, |c| paint(v, c)).unwrap();
            hits.into_iter().map(|h| h.0).collect()
        };
        let all = [PLAY, NEXT, MEDIA, WINDOW, CLOCK, CHEVRON, TRAY, TRAY + 1, DISKS, NETWORK, VOLUME, BELL];
        assert_eq!(ids(&full()), all, "everything but Prev, which the player does not offer");
        // Services that did not start leave the rest alone.
        let bare = View { media: None, window: None, tray: None, network: None, volume: None, ..full() };
        assert_eq!(ids(&bare), [CLOCK, DISKS, BELL]);
    }

    #[test]
    fn outside_the_pills_nothing_is_drawn() {
        let (image, _) = shot::render(1080.0, BAR, 1.0, None, |c| paint(&full(), c)).unwrap();
        let alpha = |x: u32, y: u32| image.bgra[((y * image.w + x) * 4 + 3) as usize];
        assert!((0..image.w).all(|x| alpha(x, 5) == 0 && alpha(x, 45) == 0));
        assert_eq!((alpha(540, 14), alpha(5, 28), alpha(470, 28)), (255, 0, 0));
    }

    #[test]
    fn signs() {
        let wifi = |bars, internet| {
            Sign::network(&network::State { link: network::Link::Wifi { ssid: String::new(), bars }, internet })
        };
        assert_ne!(wifi(1, true).glyph, wifi(4, true).glyph);
        assert_eq!((wifi(4, true).color, wifi(4, false).color), (TEAL, YELLOW));
        let glyphs = [0.0, 0.1, 0.11, 0.6, 0.61, 1.0].map(|v| Sign::volume(v, false, true).glyph);
        assert_eq!(glyphs, ['\u{f026}', '\u{f026}', '\u{f027}', '\u{f027}', '\u{f028}', '\u{f028}']);
        assert_eq!(Sign::volume(1.0, true, true), Sign::volume(0.0, false, false));
    }
}
