//! How the panel looks. A pure function of [`View`].

use crate::list::VISIBLE;
use cc_core::theme::*;
use cc_core::{Bitmap, Canvas, Id, Rect, Style, TextField};

pub const WIDTH: f32 = 580.0;
const FIELD: f32 = 52.0;
const ROW: f32 = 48.0;
const STATUS: f32 = 40.0;
/// Around the rows.
const PAD: f32 = 6.0;
const ICON: f32 = 32.0;

/// The first row on screen; the next ones follow.
pub const ROWS: Id = 100;

pub enum Picture {
    /// Still loading.
    Blank,
    Icon(Bitmap),
    Glyph(char),
}

pub struct Row {
    pub picture: Picture,
    pub title: String,
    pub hits: Vec<usize>,
    pub subtitle: String,
}

#[derive(Default)]
pub struct View {
    pub field: TextField,
    /// Only those on screen, at most six.
    pub rows: Vec<Row>,
    /// Among `rows`.
    pub selected: Option<usize>,
    pub status: Option<String>,
    /// The first row's place and the number of rows, for the scroll bar.
    pub scrolled: (usize, usize),
}

fn block(height: f32) -> f32 {
    if height > 0.0 { 1.0 + PAD + height + PAD } else { 0.0 }
}

pub fn height(v: &View) -> f32 {
    let status = if v.status.is_some() { STATUS } else { 0.0 };
    FIELD + block(v.rows.len().min(VISIBLE) as f32 * ROW + status)
}

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    let mut r = c.bounds();
    let mut search = r.take_top(FIELD);
    search.take_left(14.0);
    c.glyph('\u{f002}', search.take_left(ICON), 16.0, if v.field.is_empty() { OVERLAY0 } else { ACCENT });
    search.take_left(12.0);
    search.take_right(16.0);
    v.field.draw(c, search, 18.0, "Search", true);

    if v.rows.is_empty() && v.status.is_none() {
        return;
    }
    c.fill(Rect::new(1.0, r.y, r.w - 2.0, 1.0), 0.0, SURFACE0);
    r.take_top(1.0 + PAD);
    let mut r = r.inset(PAD, 0.0);
    let top = r.y;
    for (i, row) in v.rows.iter().take(VISIBLE).enumerate() {
        paint_row(c, r.take_top(ROW), i, row, v.selected == Some(i));
    }
    if let Some(status) = &v.status {
        c.text(status, r.take_top(STATUS), Style::new(12.5, OVERLAY1).center());
    }
    paint_scrollbar(v, c, top);
}

fn paint_row(c: &Canvas, line: Rect, i: usize, row: &Row, selected: bool) {
    c.hit(ROWS + i as Id, line);
    if selected {
        c.fill(line, RADIUS_SMALL, SURFACE0);
    }
    let mut r = line;
    r.take_left(8.0);
    let picture = r.take_left(ICON).center(ICON, ICON);
    match &row.picture {
        Picture::Icon(bitmap) => c.bitmap(bitmap, picture, 1.0),
        Picture::Glyph(glyph) => c.glyph(*glyph, picture, 19.0, if selected { ACCENT } else { SUBTEXT0 }),
        Picture::Blank => {}
    }
    r.take_left(12.0);
    r.take_right(10.0);
    let key = r.take_right(44.0);
    let quiet = if selected { SUBTEXT0 } else { OVERLAY0 };
    c.text(&format!("Alt+{}", i + 1), key, Style::new(11.0, quiet).right());
    r.take_right(8.0);
    let title = Rect::new(r.x, line.y + 7.0, r.w, 19.0);
    c.text_marked(&one_line(&row.title), title, Style::new(14.0, TEXT), &row.hits, ACCENT);
    let subtitle = Rect::new(r.x, line.y + 26.0, r.w, 16.0);
    c.text(&one_line(&row.subtitle), subtitle, Style::new(11.5, if selected { SUBTEXT0 } else { OVERLAY1 }));
}

/// A pasted command can hold anything; a row has one line.
fn one_line(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains(char::is_control) { text.replace(char::is_control, " ").into() } else { text.into() }
}

/// Only when there is more than fits.
fn paint_scrollbar(v: &View, c: &Canvas, top: f32) {
    let (first, total) = v.scrolled;
    if total <= VISIBLE {
        return;
    }
    let track = VISIBLE as f32 * ROW;
    let thumb = track * VISIBLE as f32 / total as f32;
    let y = top + (track - thumb) * first as f32 / (total - VISIBLE) as f32;
    c.fill(Rect::new(WIDTH - 4.5, y, 2.5, thumb), 1.25, SURFACE2);
}
