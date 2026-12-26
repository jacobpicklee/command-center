//! The quick settings page: four tiles, the volume and the output devices.

use crate::{PAD, WIDTH};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};
use cc_sys::network::Link;
use cc_sys::{audio, network};

pub const BLUETOOTH: Id = 20;
pub const DND: Id = 21;
pub const NETWORK: Id = 22;
pub const SETTINGS: Id = 23;
pub const MUTE: Id = 24;
pub const SLIDER: Id = 25;
pub const DEVICE: Id = 100;

const HEADER: f32 = 40.0;
const TILE: f32 = 58.0;
const GAP: f32 = 8.0;
const VOLUME: f32 = 40.0;
const HEADING: f32 = 30.0;
const ROW: f32 = 34.0;

/// The last known state. Small enough to keep while closed, so the panel opens without gaps.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// `None` until it is known.
    pub audio: Option<audio::State>,
    pub network: Option<network::State>,
    /// The inner `None` means there is no radio.
    pub bluetooth: Option<Option<bool>>,
    pub dnd: Option<bool>,
}

fn devices(v: &View) -> &[audio::Device] {
    v.audio.as_ref().map_or(&[], |a| &a.devices)
}

pub fn height(v: &View) -> f32 {
    let list = devices(v).len() as f32 * ROW;
    let heading = if list > 0.0 { HEADING } else { 0.0 };
    2.0 * PAD + HEADER + 2.0 * TILE + GAP + 10.0 + VOLUME + heading + list
}

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds().inset(PAD, PAD);
    c.text("Quick settings", r.take_top(HEADER).inset(10.0, 0.0), Style::new(16.0, TEXT).bold());

    let bluetooth = switch(BLUETOOTH, ['\u{f00af}', '\u{f00b2}'], "Bluetooth", v.bluetooth);
    let dnd = switch(DND, ['\u{f1f6}', '\u{f0f3}'], "Do not disturb", v.dnd.map(Some));
    let settings = Tile { id: SETTINGS, glyph: '\u{f013}', name: "Settings", status: "Open", look: Look::Off };
    for (i, (left, right)) in [(bluetooth, dnd), (network_tile(v.network.as_ref()), settings)].iter().enumerate() {
        let mut line = r.take_top(TILE);
        let half = (WIDTH - 2.0 * PAD - GAP) / 2.0;
        tile(c, line.take_left(half), left);
        tile(c, line.take_right(half), right);
        r.take_top(if i == 0 { GAP } else { 10.0 });
    }

    volume(v, c, r.take_top(VOLUME));
    if devices(v).is_empty() {
        return;
    }
    let heading = r.take_top(HEADING).inset(10.0, 0.0);
    c.text("Output", Rect { y: heading.y + 2.0, ..heading }, Style::new(12.0, ACCENT).bold());
    for (i, device) in devices(v).iter().enumerate() {
        let line = r.take_top(ROW);
        c.button(DEVICE + i as Id, line);
        let mut line = line.inset(10.0, 0.0);
        let mark = line.take_right(24.0);
        if device.default {
            c.text("\u{f00c}", mark, Style::new(12.0, ACCENT).right());
        }
        c.text(&device.name, line, Style::new(12.5, if device.default { TEXT } else { SUBTEXT0 }));
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    On,
    Off,
    /// Cannot be clicked.
    Missing,
}

struct Tile<'a> {
    id: Id,
    glyph: char,
    name: &'a str,
    status: &'a str,
    look: Look,
}

fn switch<'a>(id: Id, [on, off]: [char; 2], name: &'a str, state: Option<Option<bool>>) -> Tile<'a> {
    let (glyph, status, look) = match state {
        Some(Some(true)) => (on, "On", Look::On),
        Some(Some(false)) => (off, "Off", Look::Off),
        Some(None) => (off, "Not available", Look::Missing),
        None => (off, "", Look::Missing),
    };
    Tile { id, glyph, name, status, look }
}

fn network_tile(state: Option<&network::State>) -> Tile<'_> {
    let (glyph, name) = match state.map(|s| &s.link) {
        Some(Link::Wifi { ssid, bars }) => {
            let glyphs = ['\u{f092f}', '\u{f091f}', '\u{f0922}', '\u{f0925}', '\u{f0928}'];
            (glyphs[(*bars).min(4) as usize], if ssid.is_empty() { "Wi-Fi" } else { ssid.as_str() })
        }
        Some(Link::Ethernet) => ('\u{f0200}', "Ethernet"),
        Some(Link::None) | None => ('\u{f0202}', "Network"),
    };
    let status = match state {
        None => "",
        Some(s) if s.internet => "Connected",
        Some(s) if s.link == Link::None => "Not connected",
        Some(_) => "No internet",
    };
    Tile { id: NETWORK, glyph, name, status, look: Look::Off }
}

fn tile(c: &Canvas, r: Rect, t: &Tile) {
    let hover = c.is_hover(t.id);
    let (back, icon, name, status) = match t.look {
        Look::On => (if hover { ACCENT_HOVER } else { ACCENT }, CRUST, CRUST, CRUST),
        Look::Off => (if hover { SURFACE1 } else { SURFACE0 }, SUBTEXT1, TEXT, SUBTEXT0),
        Look::Missing => (MANTLE, OVERLAY0, OVERLAY1, OVERLAY0),
    };
    c.fill(r, RADIUS_SMALL, back);
    if t.look != Look::Missing {
        c.hit(t.id, r);
    }
    let mut r = r.inset(10.0, 11.0);
    c.glyph(t.glyph, r.take_left(24.0), 18.0, icon);
    r.take_left(8.0);
    c.text(t.name, r.take_top(19.0), Style::new(12.5, name));
    c.text(t.status, r, Style::new(11.0, status));
}

fn volume(v: &View, c: &Canvas, mut r: Rect) {
    let Some(audio) = &v.audio else { return };
    if audio.devices.is_empty() {
        c.text("No output device", r.inset(10.0, 0.0), Style::new(12.5, OVERLAY1));
        return;
    }
    let percent = (audio.volume * 100.0).round();
    let button = r.take_left(44.0).center(32.0, 32.0);
    c.button(MUTE, button);
    let glyph = match percent as u32 {
        _ if audio.muted => '\u{f075f}',
        0..=33 => '\u{f057f}',
        34..=66 => '\u{f0580}',
        _ => '\u{f057e}',
    };
    c.glyph(glyph, button, 18.0, if audio.muted { RED } else { TEXT });
    let number = r.take_right(54.0);
    let style = Style::new(12.5, if audio.muted { OVERLAY1 } else { SUBTEXT1 }).right();
    c.text(&format!("{percent}%"), Rect { w: number.w - 10.0, ..number }, style);
    c.slider(SLIDER, r.inset(2.0, 6.0), audio.volume);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_tile_texts() {
        let tile = |link, internet| {
            let state = network::State { link, internet };
            let t = network_tile(Some(&state));
            (t.name.to_string(), t.status.to_string())
        };
        assert_eq!(tile(Link::Ethernet, true), ("Ethernet".into(), "Connected".into()));
        assert_eq!(tile(Link::Ethernet, false).1, "No internet");
        assert_eq!(tile(Link::None, false).1, "Not connected");
        assert_eq!(tile(Link::Wifi { ssid: "Home".into(), bars: 9 }, true).0, "Home");
        assert_eq!(tile(Link::Wifi { ssid: String::new(), bars: 0 }, true).0, "Wi-Fi");
    }
}
