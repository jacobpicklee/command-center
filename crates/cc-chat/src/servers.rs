//! Servers, and the channels of the one that is open. Plain data in, pixels out.

use crate::{HEAD, Hint, PAD_X, PAD_Y, WIDTH, head, initial, nothing, part};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};
use cc_discord::{Place, State};

/// From the channels to the servers.
pub const BACK: Id = 10;
/// The first row. A click opens the server here, or the channel in Discord.
pub const PLACE: Id = 100;

/// More rows than this scroll.
const MOST: usize = 5;
const ROW: f32 = 34.0;
const LINE: f32 = 26.0;
const OUT: f32 = 8.0;
const GAP: f32 = 4.0;
/// The same whatever it shows, so that nothing on the desktop moves.
pub const SIZE: (f32, f32) = (WIDTH, 2.0 * PAD_Y + HEAD + GAP + MOST as f32 * ROW + LINE);

const CHANNEL: char = '\u{f0423}';

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub title: String,
    pub places: Vec<Place>,
    /// They are channels, not servers.
    pub inside: bool,
    /// The first row to show.
    pub top: usize,
    /// Why there are no rows.
    pub empty: String,
    pub hint: Option<Hint>,
}

impl View {
    pub fn new(state: &State, top: usize) -> View {
        let open = state.channels.as_ref();
        let (title, places, empty) = match open {
            None => ("Servers", &state.servers, "You are in no server"),
            Some(open) => {
                let server = state.servers.iter().find(|server| server.id == open.server);
                let empty = match &open.error {
                    Some(why) => why,
                    None if open.loading => "Loading…",
                    None => "No channels to read here",
                };
                (server.map_or("Channels", |server| &server.name), &open.list, empty)
            }
        };
        View {
            title: title.to_owned(),
            places: places.clone(),
            inside: open.is_some(),
            top: top.min(places.len().saturating_sub(MOST)),
            empty: empty.to_owned(),
            hint: Hint::new(&state.link),
        }
    }

    pub fn place(&self, id: Id) -> Option<&Place> {
        self.places.get(id.checked_sub(PLACE)? as usize)
    }
}

pub fn paint(view: &View, c: &Canvas) {
    let mut r = c.bounds().inset(PAD_X, PAD_Y);
    head(&view.title, &mut r.take_top(HEAD), c);
    if let Some(hint) = &view.hint {
        return hint.fill(r, c);
    }
    let bottom = r.take_bottom(LINE);
    if view.inside {
        c.link(BACK, bottom, "All servers");
    }
    if let Some(part) = part(view.top, MOST, view.places.len()) {
        c.text(&part, bottom, Style::new(11.5, OVERLAY1));
    }
    if view.places.is_empty() {
        return nothing(&view.empty, r, c);
    }
    r.take_top(GAP);
    for (i, place) in view.places.iter().enumerate().skip(view.top).take(MOST) {
        row(place, view.inside, PLACE + i as Id, r.take_top(ROW), c);
    }
}

fn row(place: &Place, channel: bool, id: Id, mut r: Rect, c: &Canvas) {
    c.button(id, r.inset(-OUT, 1.0));
    let side = r.take_left(24.0).center(24.0, 24.0);
    if channel {
        c.glyph(CHANNEL, side, 16.0, OVERLAY1);
    } else {
        initial(&place.name, side, c);
    }
    r.take_left(10.0);
    c.text(&place.name, r, Style::new(13.0, TEXT));
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot::render;
    use cc_discord::{Channels, Link};

    fn places(count: usize) -> Vec<Place> {
        (0..count).map(|n| Place { id: n.to_string(), name: format!("P{n}") }).collect()
    }

    fn inside(count: usize) -> State {
        let channels = Channels { server: "1".into(), list: places(count), loading: false, error: None };
        State { link: Link::On, servers: places(3), channels: Some(channels), ..State::default() }
    }

    fn ids(view: &View) -> Vec<Id> {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let (w, h) = SIZE;
        let areas = render(w, h, 1.0, None, |c| paint(view, c)).unwrap().1;
        for (id, r) in &areas {
            assert!(r.x > 0.0 && r.y > 0.0 && r.right() < w && r.bottom() < h, "{id}: {r:?}");
        }
        areas.into_iter().map(|area| area.0).collect()
    }

    #[test]
    fn into_a_server_and_back() {
        let outside = View::new(&State { channels: None, ..inside(0) }, 0);
        assert_eq!(ids(&outside), [PLACE, PLACE + 1, PLACE + 2]);
        let inside = View::new(&inside(2), 0);
        assert_eq!((inside.title.as_str(), ids(&inside)), ("P1", vec![BACK, PLACE, PLACE + 1]));
    }

    #[test]
    fn many_channels_scroll_and_keep_their_ids() {
        let view = View::new(&inside(60), 99);
        assert_eq!(view.top, 55);
        assert_eq!(ids(&view), [BACK, PLACE + 55, PLACE + 56, PLACE + 57, PLACE + 58, PLACE + 59]);
        assert_eq!(view.place(PLACE + 55).unwrap().name, "P55");
        assert_eq!(view.place(BACK), None);
    }

    #[test]
    fn there_is_a_way_back_from_nothing() {
        assert_eq!(ids(&View::new(&inside(0), 0)), [BACK]);
        assert_eq!(ids(&View::new(&State { link: Link::SignedOut, ..inside(2) }, 0)), [crate::CONNECT]);
    }
}
