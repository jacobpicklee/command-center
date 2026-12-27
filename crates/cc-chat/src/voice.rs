//! The call: who is in it, who talks, and the buttons. Plain data in, pixels out.

use crate::{HEAD, Hint, PAD_X, PAD_Y, WIDTH, head, initial, nothing};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};
use cc_discord::{Person, State};

pub const MUTE: Id = 10;
pub const DEAFEN: Id = 11;
pub const LEAVE: Id = 12;

/// More people than this become a number.
const MOST: usize = 5;
const ROW: f32 = 30.0;
const BUTTON: f32 = 36.0;
const GAP: f32 = 6.0;
const LINE: f32 = 18.0;
/// The same whatever it shows, so that nothing on the desktop moves.
pub const SIZE: (f32, f32) = (WIDTH, 2.0 * PAD_Y + HEAD + GAP + MOST as f32 * ROW + LINE + GAP + BUTTON);

const MIC: char = '\u{f036c}';
const MIC_OFF: char = '\u{f036d}';
const EARS: char = '\u{f02cb}';
const EARS_OFF: char = '\u{f07ce}';
const HANG_UP: char = '\u{f03f5}';

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub title: String,
    pub people: Vec<Person>,
    /// How many there are beyond `people`.
    pub more: usize,
    pub in_call: bool,
    pub mute: bool,
    pub deaf: bool,
    pub error: Option<String>,
    pub hint: Option<Hint>,
}

impl View {
    pub fn new(state: &State) -> View {
        let call = state.call.as_ref();
        let all = call.map_or(&[][..], |call| &call.people);
        // One line for "1 more" could as well be that person.
        let fits = if all.len() <= MOST { all.len() } else { MOST - 1 };
        let title = match call {
            Some(call) if call.name.is_empty() => "Call",
            Some(call) => &call.name,
            None => "Call",
        };
        View {
            title: title.to_owned(),
            people: all.iter().take(fits).cloned().collect(),
            more: all.len() - fits,
            in_call: call.is_some(),
            mute: state.mute,
            deaf: state.deaf,
            error: state.error.clone(),
            hint: Hint::new(&state.link),
        }
    }
}

pub fn paint(view: &View, c: &Canvas) {
    let mut r = c.bounds().inset(PAD_X, PAD_Y);
    let mut line = r.take_top(HEAD);
    let count = view.people.len() + view.more;
    if count > 0 {
        c.text(&count.to_string(), line.take_right(36.0), Style::new(12.0, SUBTEXT0).right());
    }
    head(&view.title, &mut line, c);
    if let Some(hint) = &view.hint {
        return hint.fill(r, c);
    }
    buttons(view, r.take_bottom(BUTTON), c);
    r.take_bottom(GAP);
    if let Some(error) = &view.error {
        c.text(error, r.take_bottom(LINE), Style::new(11.5, RED));
    }
    if !view.in_call {
        return nothing("Not in a call", r, c);
    }
    r.take_top(GAP);
    for one in &view.people {
        person(one, r.take_top(ROW), c);
    }
    if view.more > 0 {
        let mut row = r.take_top(ROW);
        row.take_left(32.0);
        c.text(&format!("and {} more", view.more), row, Style::new(12.0, SUBTEXT0));
    }
}

fn person(person: &Person, mut row: Rect, c: &Canvas) {
    let place = row.take_left(22.0).center(22.0, 22.0);
    if person.talking {
        c.fill(place.inset(-2.0, -2.0), 13.0, GREEN);
        c.fill(place, 11.0, BASE);
    }
    initial(&person.name, place.inset(1.0, 1.0), c);
    row.take_left(10.0);
    for (on, glyph) in [(person.deaf, EARS_OFF), (person.mute, MIC_OFF)] {
        if on {
            c.glyph(glyph, row.take_right(20.0), 14.0, OVERLAY1);
        }
    }
    row.take_right(6.0);
    let style = Style::new(13.0, if person.talking { GREEN } else { TEXT });
    c.text(&person.name, row, if person.talking { style.bold() } else { style });
}

fn buttons(view: &View, mut row: Rect, c: &Canvas) {
    let count = if view.in_call { 3.0 } else { 2.0 };
    let w = (row.w - (count - 1.0) * 8.0) / count;
    // Deafened is muted too, whatever the microphone is set to.
    let mute = view.mute || view.deaf;
    let first = if mute { (MIC_OFF, "Muted") } else { (MIC, "Mute") };
    let second = if view.deaf { (EARS_OFF, "Deafened") } else { (EARS, "Deafen") };
    toggle(MUTE, row.take_left(w), first, mute, c);
    row.take_left(8.0);
    toggle(DEAFEN, row.take_left(w), second, view.deaf, c);
    if view.in_call {
        row.take_left(8.0);
        let over = c.is_hover(LEAVE);
        c.hit(LEAVE, row);
        c.fill(row, RADIUS_SMALL, if over { RED } else { SURFACE0 });
        label(row, (HANG_UP, "Leave"), if over { CRUST } else { RED }, c);
    }
}

fn toggle(id: Id, r: Rect, what: (char, &str), on: bool, c: &Canvas) {
    let over = c.is_hover(id);
    let (back, front) = match (on, over) {
        (true, false) => (ACCENT, CRUST),
        (true, true) => (ACCENT_HOVER, CRUST),
        (false, false) => (SURFACE0, TEXT),
        (false, true) => (SURFACE1, TEXT),
    };
    c.hit(id, r);
    c.fill(r, RADIUS_SMALL, back);
    label(r, what, front, c);
}

fn label(r: Rect, (glyph, text): (char, &str), color: Color, c: &Canvas) {
    let style = Style::new(12.5, color).bold();
    let w = 18.0 + 6.0 + c.measure(text, &style);
    let mut r = Rect { x: r.x + ((r.w - w) / 2.0).round(), w: w + 2.0, ..r };
    c.glyph(glyph, r.take_left(18.0), 15.0, color);
    r.take_left(6.0);
    c.text(text, r, style);
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot::render;
    use cc_discord::{Call, Link};

    fn state(people: usize) -> State {
        let people = (0..people).map(|n| Person { id: n.to_string(), name: format!("P{n}"), ..Person::default() });
        let call = Call { channel: "1".into(), name: "General".into(), people: people.collect() };
        State { link: Link::On, call: Some(call), ..State::default() }
    }

    fn ids(state: &State) -> Vec<Id> {
        let _ = unsafe { windows::Win32::System::Com::CoInitializeEx(None, Default::default()) };
        let view = View::new(state);
        let (w, h) = SIZE;
        let areas = render(w, h, 1.0, None, |c| paint(&view, c)).unwrap().1;
        for (id, r) in &areas {
            assert!(r.x > 0.0 && r.y > 0.0 && r.right() < w && r.bottom() < h, "{id}: {r:?}");
        }
        areas.into_iter().map(|area| area.0).collect()
    }

    #[test]
    fn many_people_become_a_number() {
        let shown = |people| (View::new(&state(people)).people.len(), View::new(&state(people)).more);
        assert_eq!(shown(3), (3, 0));
        assert_eq!(shown(MOST), (MOST, 0));
        assert_eq!(shown(MOST + 1), (MOST - 1, 2));
    }

    #[test]
    fn only_what_works_can_be_clicked() {
        assert_eq!(ids(&state(2)), [MUTE, DEAFEN, LEAVE]);
        assert_eq!(ids(&State { call: None, ..state(0) }), [MUTE, DEAFEN]);
        assert!(ids(&State::default()).is_empty());
        assert_eq!(ids(&State { link: Link::SignedOut, ..State::default() }), [crate::CONNECT]);
    }
}
