//! How the panel looks. A pure function of [`View`].

use crate::list::VISIBLE;
use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Rect, Style, TextField};

pub const WIDTH: f32 = 480.0;
const FIELD: f32 = 48.0;
const ROW: f32 = 54.0;
const STATUS: f32 = 56.0;
const PAD: f32 = 6.0;
const FOOT: f32 = 30.0;
/// The most room for a picture.
pub const PICTURE_W: f32 = 96.0;
pub const PICTURE_H: f32 = 42.0;

/// The first row on screen; the next ones follow.
pub const ROWS: Id = 100;

pub enum What {
    Text(String),
    /// `None` until it is decoded. With its size in logical pixels.
    Picture(Option<(Bitmap, f32, f32)>),
    Other,
}

pub struct Row {
    pub what: What,
    pub age: String,
}

#[derive(Default)]
pub struct View {
    pub field: TextField,
    /// Only those on screen.
    pub rows: Vec<Row>,
    /// Among `rows`.
    pub selected: usize,
    pub status: Option<&'static str>,
    /// The first row's place and the number of rows, for the scroll bar.
    pub scrolled: (usize, usize),
}

pub fn height(v: &View) -> f32 {
    let list = if v.status.is_some() { STATUS } else { v.rows.len() as f32 * ROW };
    FIELD + 1.0 + PAD + list + PAD + FOOT
}

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds();
    let mut search = r.take_top(FIELD);
    search.take_left(16.0);
    c.glyph('\u{f0ea}', search.take_left(20.0), 15.0, if v.field.is_empty() { OVERLAY0 } else { ACCENT });
    search.take_left(12.0);
    search.take_right(16.0);
    v.field.draw(c, search, 16.0, "Clipboard", true);
    c.fill(r.take_top(1.0).inset(1.0, 0.0), 0.0, SURFACE0);

    let foot = r.take_bottom(FOOT);
    c.text("Enter pastes   Delete removes", foot.inset(16.0, 0.0), Style::new(11.0, OVERLAY0));
    r.take_top(PAD);
    let mut list = r.inset(PAD, 0.0);
    if let Some(status) = v.status {
        return c.text(status, list.take_top(STATUS), Style::new(13.0, OVERLAY1).center());
    }
    let top = list.y;
    for (i, row) in v.rows.iter().take(VISIBLE).enumerate() {
        paint_row(c, list.take_top(ROW), i, row, v.selected == i);
    }
    let (first, total) = v.scrolled;
    if total > VISIBLE {
        let track = VISIBLE as f32 * ROW;
        let thumb = track * VISIBLE as f32 / total as f32;
        let y = top + (track - thumb) * first as f32 / (total - VISIBLE) as f32;
        c.fill(Rect::new(WIDTH - 4.5, y, 2.5, thumb), 1.25, SURFACE2);
    }
}

fn paint_row(c: &Canvas, line: Rect, i: usize, row: &Row, selected: bool) {
    c.hit(ROWS + i as Id, line);
    if selected {
        c.fill(line, RADIUS_SMALL, SURFACE0);
    }
    let mut r = line.inset(10.0, 6.0);
    let age = r.take_right(56.0);
    c.text(&row.age, age, Style::new(11.0, if selected { SUBTEXT0 } else { OVERLAY0 }).right());
    r.take_right(10.0);
    let quiet = Style::new(13.0, OVERLAY1);
    match &row.what {
        What::Text(text) => {
            let style = Style::new(13.0, TEXT);
            let h = cc_core::paragraph_height(text, r.w, &style, 2);
            c.paragraph(text, r.center(r.w, h), style, 2);
        }
        What::Picture(Some((bitmap, w, h))) => {
            let place = Rect::new(r.x, r.center(*w, *h).y, *w, *h);
            c.bitmap(bitmap, place, 1.0);
            c.outline(place, 0.0, SURFACE2);
        }
        What::Picture(None) => c.text("Picture", r, quiet),
        What::Other => c.text("Something without a preview", r, quiet),
    }
}

/// The start of a text on one line, with every gap as a single space.
pub fn flat(text: &str) -> String {
    let mut out = String::new();
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().take(200));
        // More than two lines hold.
        if out.len() > 300 {
            break;
        }
    }
    out
}

pub fn age(seconds: i64) -> String {
    match seconds {
        ..60 => "now".into(),
        60..3_600 => format!("{} min", seconds / 60),
        3_600..86_400 => format!("{} h", seconds / 3_600),
        _ => format!("{} d", seconds / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_texts_become_short_lines() {
        assert_eq!(flat("  fn main() {\r\n\t\tprintln!();\n}\0 "), "fn main() { println!(); }");
        assert_eq!(flat(" \n\t"), "");
        assert!(flat(&"word ".repeat(10_000)).len() < 600);
        assert!(flat(&"ä".repeat(10_000)).chars().count() == 200);
    }

    #[test]
    fn ages() {
        let texts = [-5, 59, 60, 3_599, 3_600, 86_399, 86_400 * 3].map(age);
        assert_eq!(texts, ["now", "now", "1 min", "59 min", "1 h", "23 h", "3 d"]);
    }
}
