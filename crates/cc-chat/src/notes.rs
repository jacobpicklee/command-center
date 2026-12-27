//! New messages, as Discord announces them. Plain data in, pixels out.

use crate::{HEAD, Hint, PAD_X, PAD_Y, WIDTH, head, nothing};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style};
use cc_discord::{Note, State};

pub const CLEAR: Id = 10;
/// The first row. A click opens the message in Discord.
pub const NOTE: Id = 100;

const MOST: usize = 5;
const ROW: f32 = 46.0;
const GAP: f32 = 4.0;
/// The same whatever it shows, so that nothing on the desktop moves.
pub const SIZE: (f32, f32) = (WIDTH, 2.0 * PAD_Y + HEAD + GAP + MOST as f32 * ROW);
/// How far the background of a row under the pointer reaches beyond its text.
const OUT: f32 = 8.0;

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub notes: Vec<Note>,
    /// How many there are beyond `notes`.
    pub more: usize,
    pub hint: Option<Hint>,
}

impl View {
    pub fn new(state: &State) -> View {
        // Messages that came before the connection ended are still worth reading.
        let hint = Hint::new(&state.link).filter(|hint| state.notes.is_empty() || hint.button.is_some());
        let rows = MOST - usize::from(hint.is_some());
        let notes: Vec<Note> = state.notes.iter().take(rows).cloned().collect();
        let more = state.notes.len() - notes.len();
        View { notes, more, hint }
    }

    pub fn note(&self, row: usize) -> Option<&Note> {
        self.notes.get(row)
    }
}

pub fn paint(view: &View, c: &Canvas) {
    let mut r = c.bounds().inset(PAD_X, PAD_Y);
    let mut line = r.take_top(HEAD);
    if !view.notes.is_empty() {
        let text = if view.more > 0 { format!("Clear all {}", view.notes.len() + view.more) } else { "Clear".into() };
        let side = line.take_right(c.measure(&text, &Style::new(13.0, TEXT)) + 8.0);
        c.link(CLEAR, side, &text);
        line.take_right(8.0);
    }
    head("Messages", &mut line, c);
    match &view.hint {
        Some(hint) if view.notes.is_empty() => return hint.fill(r, c),
        None if view.notes.is_empty() => return nothing("Nothing new", r, c),
        _ => {}
    }
    r.take_top(GAP);
    if let Some(hint) = &view.hint {
        hint.paint(r.take_top(ROW), c);
    }
    for (i, note) in view.notes.iter().enumerate() {
        row(note, NOTE + i as Id, r.take_top(ROW), c);
    }
}

fn row(note: &Note, id: Id, r: Rect, c: &Canvas) {
    c.button(id, r.inset(-OUT, 1.0));
    let mut r = r.inset(0.0, 5.0);
    let mut line = r.take_top(19.0);
    let small = Style::new(11.0, OVERLAY1);
    c.text(&note.at, line.take_right(c.measure(&note.at, &small) + 2.0), small.right());
    line.take_right(8.0);
    c.text(&note.title, line, Style::new(13.0, TEXT).bold());
    c.text(&note.body, r, Style::new(12.0, SUBTEXT0));
}

#[cfg(test)]
mod tests {
    use super::*;
    use cc_core::shot::render;
    use cc_discord::Link;

    fn state(link: Link, notes: usize) -> State {
        let note = |n: usize| Note { channel: n.to_string(), title: "A".into(), body: "B".into(), at: "12:34".into() };
        State { link, notes: (0..notes).map(note).collect(), ..State::default() }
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
    fn each_message_can_be_clicked() {
        assert!(ids(&state(Link::On, 0)).is_empty());
        assert_eq!(ids(&state(Link::On, 2)), [CLEAR, NOTE, NOTE + 1]);
        assert_eq!(ids(&state(Link::On, 20)).len(), 1 + MOST);
    }

    #[test]
    fn messages_outlive_the_connection() {
        assert_eq!(ids(&state(Link::Off, 1)), [CLEAR, NOTE]);
        assert_eq!(ids(&state(Link::SignedOut, 1)), [CLEAR, crate::CONNECT, NOTE]);
        assert_eq!(ids(&state(Link::SignedOut, 0)), [crate::CONNECT]);
        // The button takes the place of one.
        assert_eq!(ids(&state(Link::SignedOut, 20)).len(), 2 + MOST - 1);
        assert_eq!(View::new(&state(Link::SignedOut, 20)).more, 20 - MOST + 1);
    }
}
