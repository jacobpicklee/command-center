//! What one bar shows, and how it is drawn. A bar is drawn again only when its `View` differs from the last.

use crate::icons::Icon;
use crate::layout::{self, Layout, Song, Texts, Wanted, layout};
use crate::text;
use cc_core::theme::*;
use cc_core::{Canvas, Id, Image, Playing, Rect, Style};
use cc_sys::network;

pub const MEDIA: Id = 1;
pub const CLOCK: Id = 2;
pub const CHEVRON: Id = 3;
pub const DISKS: Id = 4;
pub const NETWORK: Id = 5;
pub const VOLUME: Id = 6;
pub const BELL: Id = 7;
/// Plus the index into `Tray::icons`.
pub const TRAY: Id = 100;

#[derive(Clone, Default, PartialEq)]
pub struct View {
    pub media: Option<Media>,
    pub clock: String,
    pub tray: Option<Tray>,
    /// The popup is open.
    pub disks: bool,
    pub network: Option<Sign>,
    pub volume: Option<Volume>,
    pub unread: bool,
}

/// What is playing.
#[derive(Clone, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    /// False while paused.
    pub playing: bool,
    /// Without a picture if there is no cover.
    pub cover: Icon,
    /// Of the monitor, to put the cover on whole pixels.
    pub scale: f32,
}

/// More of a title or an artist than any bar shows.
const LONGEST: usize = 100;
const COVER_RADIUS: f32 = 5.0;

impl Media {
    /// `None` without a title. `cover` is made by [`cover`] for the same `scale`.
    pub fn new(playing: &Playing, cover: Icon, scale: f32) -> Option<Media> {
        let title = text::cut(&playing.title, LONGEST);
        let artist = text::cut(&playing.artist, LONGEST);
        (!title.is_empty()).then_some(Media { title, artist, playing: playing.playing, cover, scale })
    }
}

/// The cover as it goes on a monitor of this scale: pixel for pixel, with rounded corners.
pub fn cover(image: &Image, scale: f32) -> Icon {
    Icon::rounded(image, cover_px(scale), COVER_RADIUS * scale)
}

fn cover_px(scale: f32) -> u32 {
    (layout::COVER * scale).round() as u32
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
            (network::Link::None, _) | (_, false) => RED,
            _ => YELLOW,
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
        Sign { glyph, color: YELLOW }
    }
}

const TITLE: Style = Style::new(14.0, TEXT);

impl View {
    pub fn layout(&self, width: f32, measure: impl Fn(&str, &Style) -> f32) -> Layout {
        let tray = self.tray.as_ref();
        let wanted = Wanted {
            media: self
                .media
                .as_ref()
                .map(|m| Texts { title: measure(&m.title, &TITLE), artist: measure(&m.artist, &TITLE) }),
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

    if let (Some(media), Some(song)) = (&v.media, &l.media) {
        paint_media(media, c, song);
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

fn paint_media(m: &Media, c: &Canvas, song: &Song) {
    fill(c, song.pill);
    c.hit(MEDIA, song.pill);
    if c.is_hover(MEDIA) {
        c.fill(song.pill.inset(layout::PAD, layout::PAD), RADIUS_SMALL, SURFACE0);
    }
    paint_cover(m, c, song.cover);
    // Cut here and not while drawing, to know where each text ends.
    let measure = |text: &str| c.measure(text, &TITLE);
    let shorten = |whole: &str, place: Option<Rect>| {
        place.map_or_else(String::new, |r| text::shorten(whole, |part| measure(part) <= r.w))
    };
    let (title, artist) = (shorten(&m.title, song.title), shorten(&m.artist, song.artist));
    let song = song.close_up(measure(&title), measure(&artist));
    // Paused is dimmed.
    let style = if m.playing { TITLE } else { TITLE.color(OVERLAY1) };
    if let Some(r) = song.title {
        c.text(&title, r, style);
    }
    if let Some(r) = song.dot {
        c.text("·", r, style.center());
    }
    if let Some(r) = song.artist {
        c.text(&artist, r, style);
    }
}

fn paint_cover(m: &Media, c: &Canvas, cell: Rect) {
    let Some(bitmap) = &m.cover.bitmap else {
        return c.glyph('\u{f001}', cell, 14.0, if m.playing { SUBTEXT0 } else { OVERLAY1 });
    };
    // At 125% the cell starts between two pixels, which would blur the picture.
    let snap = |v: f32| (v * m.scale).round() / m.scale;
    let side = cover_px(m.scale) as f32 / m.scale;
    c.bitmap(bitmap, Rect::new(snap(cell.x), snap(cell.y), side, side), if m.playing { 1.0 } else { 0.45 });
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
        let opacity = if item.hidden && !c.is_hover(id) { 0.5 } else { 1.0 };
        if item.icon.pale {
            let back = if c.is_hover(id) { TEXT } else { SUBTEXT0 };
            c.fill(cell.center(22.0, 22.0), RADIUS_SMALL, back.alpha(opacity));
        }
        paint_icon(c, &item.icon, cell, opacity);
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
            media: Media::new(&playing("A song", "A band"), Icon::default(), 1.0),
            clock: "Dec 20, 03:45".into(),
            tray: Some(Tray { chevron: true, expanded: true, icons: vec![item(5, true), item(9, false)] }),
            disks: false,
            network: Some(Sign::network(&network::State::default())),
            volume: Some(Volume { sign: Sign::volume(0.5, false, true), percent: None }),
            unread: false,
        }
    }

    fn playing(title: &str, artist: &str) -> Playing {
        Playing { title: title.into(), artist: artist.into(), playing: true, cover: None }
    }

    #[test]
    fn nothing_to_name_means_no_pill() {
        let media = |title, artist| Media::new(&playing(title, artist), Icon::default(), 1.0);
        assert!(media("", "A band").is_none());
        assert!(media(" \r\n ", "A band").is_none());
        let one = media(" Two\nlines ", "").unwrap();
        assert_eq!((one.title.as_str(), one.artist.as_str()), ("Two lines", ""));
        let long = "a".repeat(5000);
        assert_eq!(media(&long, "b").unwrap().title.chars().count(), LONGEST + 1);
    }

    #[test]
    fn covers_are_made_for_the_scale() {
        let image = Image { w: 64, h: 64, bgra: vec![255; 64 * 64 * 4] };
        assert_eq!([1.0, 1.25, 1.5, 2.0].map(cover_px), [20, 25, 30, 40]);
        assert!(cover(&image, 1.0).bitmap.is_some());
        assert!(cover(&image, 1.0) != cover(&image, 1.5));
        let broken = Image { w: 64, h: 64, bgra: Vec::new() };
        assert!(cover(&broken, 1.0).bitmap.is_none(), "the glyph takes its place");
    }

    #[test]
    fn clickable_areas() {
        let ids = |v: &View| -> Vec<Id> {
            let (_, hits) = shot::render(1920.0, BAR, 1.0, None, |c| paint(v, c)).unwrap();
            hits.into_iter().map(|h| h.0).collect()
        };
        let all = [MEDIA, CLOCK, CHEVRON, TRAY, TRAY + 1, DISKS, NETWORK, VOLUME, BELL];
        assert_eq!(ids(&full()), all);
        // Nothing playing, and services that did not start, leave the rest alone.
        let bare = View { media: None, tray: None, network: None, volume: None, ..full() };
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
        assert_eq!((wifi(4, true).color, wifi(4, false).color), (YELLOW, RED));
        let glyphs = [0.0, 0.1, 0.11, 0.6, 0.61, 1.0].map(|v| Sign::volume(v, false, true).glyph);
        assert_eq!(glyphs, ['\u{f026}', '\u{f026}', '\u{f027}', '\u{f027}', '\u{f028}', '\u{f028}']);
        assert_eq!(Sign::volume(1.0, true, true), Sign::volume(0.0, false, false));
    }
}
