//! What the widget of World of Warcraft looks like. Plain data in, pixels out.

use super::flow::{Flow, Row, Step};
use super::line::{Line, Press as LinePress};
use crate::text::{Card, CardButton, Press};
use crate::widget::{self, End, GAP, HEAD, PAD_X, PAD_Y, ROW, WIDTH, card_height, paint_icon, paint_note, paint_row};
use cc_core::theme::{ACCENT, GREEN, OVERLAY1, PEACH, TEXT};
use cc_core::{Bitmap, Canvas, Id, Look, Rect, Style};
use cc_play::wow::Wow;

/// Of a row, plus its number.
pub const PLAY: Id = 1000;
/// The end of the line about addons.
pub const ADDONS: Id = 1100;
const LINE: f32 = 28.0;

#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub rows: Vec<(Wow, Row)>,
    /// What shows below the name of a game that nobody plays.
    pub about: Vec<String>,
    pub card: Option<Card>,
    pub line: Option<Line>,
}

impl View {
    /// `games` are those that are installed.
    pub fn new(flow: &Flow, games: &[Wow]) -> View {
        let card = flow.trouble().map(|t| Card {
            title: t.title.clone(),
            detail: t.why.clone(),
            button: Some(CardButton { press: Press::Dismiss, glyph: '\u{f00c}', word: "OK", on: true }),
            bad: true,
            ..Card::default()
        });
        View { rows: games.iter().map(|&wow| (wow, flow.row(wow))).collect(), card, about: Vec::new(), line: None }
    }

    pub fn size(&self) -> (f32, f32) {
        let card = self.card.as_ref().map_or(0.0, |card| 10.0 + card_height(card));
        let line = if self.line.is_some() { GAP + LINE } else { 0.0 };
        (WIDTH, (2.0 * PAD_Y + HEAD + card + line + self.rows.len() as f32 * (GAP + ROW)).ceil())
    }
}

pub fn paint(view: &View, icon: Option<&Bitmap>, c: &Canvas) {
    let mut r = c.bounds().inset(PAD_X, PAD_Y);
    let title = paint_icon(icon, r.take_top(HEAD), c);
    c.text("World of Warcraft", title, Style::new(14.0, TEXT).bold());
    if let Some(card) = &view.card {
        r.take_top(10.0);
        paint_note(card, r.take_top(card_height(card)), c);
    }
    let mut primary = view.card.is_none();
    for (i, (wow, row)) in view.rows.iter().enumerate() {
        r.take_top(GAP);
        let blocked = if let Row::Blocked(by) = row { blocked(by) } else { String::new() };
        let (end, about, color) = match row {
            Row::Play => (End::Play, view.about.get(i).map_or("", |a| a.as_str()), OVERLAY1),
            Row::Blocked(_) => (End::NoPlay, blocked.as_str(), OVERLAY1),
            Row::Playing => (End::Says("Playing", GREEN, Some(('\u{f2d0}', "Show"))), "", OVERLAY1),
            Row::Frozen => (End::ForceClose, "Does not react", PEACH),
            Row::Busy(step) => busy(*step),
        };
        let row = widget::Row { glyph: '\u{f11b}', name: wow.name(), about: (about, color), id: PLAY + i as Id, end };
        paint_row(c, r.take_top(ROW), &row, &mut primary);
    }
    if let Some(line) = &view.line {
        r.take_top(GAP);
        paint_line(line, r.take_top(LINE), c);
    }
}

fn paint_line(line: &Line, r: Rect, c: &Canvas) {
    let mut r = r.inset(2.0, 0.0);
    match line.end {
        Some((LinePress::Update, word)) => {
            c.push(ADDONS, r.take_right(110.0), '\u{f019}', word, Look::Plain);
        }
        Some((_, word)) => {
            let w = c.measure(word, &Style::new(11.5, TEXT)) + 12.0;
            c.link(ADDONS, r.take_right(w), word);
        }
        None => {}
    }
    r.take_right(8.0);
    c.text(&line.text, r, Style::new(12.0, if line.bad { PEACH } else { OVERLAY1 }));
}

fn blocked(by: &str) -> String {
    if by.is_empty() { String::new() } else { format!("{by} is running") }
}

fn busy(step: Step) -> (End, &'static str, cc_core::Color) {
    let cancel = Some(('\u{f00d}', "Cancel"));
    let waits = |word| End::Says(word, ACCENT, cancel);
    match step {
        Step::Looking => (waits("Checking"), "", OVERLAY1),
        Step::CleaningUp => (waits("Waiting"), "Closing an old WoW", OVERLAY1),
        Step::SigningIn => (waits("Signing in"), "", OVERLAY1),
        Step::SignIn => (waits("Waiting"), "Sign in to Battle.net", PEACH),
        Step::Updating => (waits("Updating"), "Starts after that", OVERLAY1),
        Step::StartUpdate => (waits("Waiting"), "Update it in Battle.net", PEACH),
        Step::Starting => (End::Says("Starting", ACCENT, None), "", OVERLAY1),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::CARD;
    use cc_core::shot;

    fn hits(rows: [Row; 2], card: bool) -> Vec<Id> {
        cc_base::keep_mta();
        let card = card.then(|| Card {
            detail: "Why it happened, in many words. ".repeat(9),
            button: Some(CardButton { press: Press::Dismiss, glyph: ' ', word: "OK", on: true }),
            ..Card::default()
        });
        let line = Line { text: "Addons ".repeat(20), bad: false, end: Some((LinePress::Update, "Update all")) };
        let rows = Wow::ALL.into_iter().zip(rows).collect();
        let view = View { rows, card, about: vec!["9 addon updates".into()], line: Some(line) };
        let (w, h) = view.size();
        let hits = shot::render(w, h, 1.0, None, |c| paint(&view, None, c)).unwrap().1;
        for (id, r) in &hits {
            assert!(r.x >= PAD_X && r.right() <= w - PAD_X && r.y >= PAD_Y && r.bottom() <= h - PAD_Y, "{id}: {r:?}");
        }
        assert_eq!(hits.last().map(|(id, _)| *id), Some(ADDONS));
        hits.into_iter().map(|(id, _)| id).filter(|id| *id != ADDONS).collect()
    }

    #[test]
    fn what_can_be_pressed() {
        assert_eq!(hits([Row::Play, Row::Play], false), [PLAY, PLAY + 1]);
        assert_eq!(hits([Row::Play, Row::Play], true), [CARD, PLAY, PLAY + 1]);
        assert_eq!(hits([Row::Playing, Row::Blocked("Forever")], false), [PLAY]);
        assert_eq!(hits([Row::Blocked(""), Row::Frozen], false), [PLAY + 1]);
        assert_eq!(hits([Row::Busy(Step::Updating), Row::Blocked("")], false), [PLAY]);
        assert_eq!(hits([Row::Busy(Step::Starting), Row::Blocked("")], false), [0; 0], "too late to cancel");
    }
}
