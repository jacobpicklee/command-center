//! The page in the overlay: a switch for each widget. Plain data in, pixels out.

use cc_core::theme::{OVERLAY1, SUBTEXT0, TEXT};
use cc_core::{Canvas, Id, Page, Style};

/// Of a widget's switch, plus its number.
pub const SWITCH: Id = 1;

const ROW: f32 = 48.0;
const SMALL: Style = Style::new(11.5, OVERLAY1);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct View {
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: &'static str,
    pub name: &'static str,
    pub about: &'static str,
    pub on: bool,
}

pub fn paint(view: &View, c: &Canvas) {
    let mut r = Page::AREA;
    c.text("Widgets", r.take_top(34.0), Style::new(19.0, TEXT).bold());
    c.text("On the desktop, behind all windows. Drag them where you want them", r.take_top(22.0), SMALL);
    r.take_top(14.0);
    if view.rows.is_empty() {
        let text = "Widgets come from other modules. Turn on Games or Music.";
        c.paragraph(text, r, Style::new(13.0, SUBTEXT0), 2);
    }
    for (i, row) in view.rows.iter().enumerate() {
        let id = SWITCH + i as Id;
        let line = r.take_top(ROW);
        c.button(id, line);
        let mut line = line.inset(14.0, 0.0);
        c.switch(id, line.take_right(40.0), row.on);
        c.text(row.name, line.take_left(180.0), Style::new(14.0, TEXT));
        c.text(row.about, line, SMALL);
    }
}
