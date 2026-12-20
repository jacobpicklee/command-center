//! What the panel shows, as plain data, and how it is painted.

use crate::icons::Size;
use crate::layout::{LETTER, Layout, Lines, ROW, layout};
use crate::model::{Entry, Found, letter};
use crate::nav::{Focus, Power, Shape};
use cc_core::theme::*;
use cc_core::{Canvas, Id, Rect, Style, TextField};

pub const PINNED: Id = 1_000;
pub const LISTED: Id = 10_000;
const BUTTON: Id = 10;

/// The footer button's id.
pub fn button_id(p: Power) -> Id {
    BUTTON + p as Id
}

/// What a clickable area stands for.
pub fn focus_of(id: Id) -> Option<Focus> {
    if let Some(p) = Power::ALL.into_iter().find(|&p| button_id(p) == id) {
        return Some(Focus::Button(p));
    }
    match id {
        LISTED.. => Some(Focus::Row((id - LISTED) as usize)),
        PINNED.. => Some(Focus::Pinned((id - PINNED) as usize)),
        _ => None,
    }
}

pub fn id_of(focus: Focus) -> Id {
    match focus {
        Focus::Pinned(i) => PINNED + i as Id,
        Focus::Row(i) => LISTED + i as Id,
        Focus::Button(p) => button_id(p),
    }
}

#[derive(Default)]
pub struct View {
    pub width: f32,
    pub height: f32,
    /// Every app, in list order.
    pub apps: Vec<Entry>,
    /// The catalog has not answered yet.
    pub loading: bool,
    /// Indices into `apps`.
    pub pins: Vec<usize>,
    pub query: TextField,
    /// What the query matches; used while there is a query.
    pub found: Vec<Found>,
    pub scroll: f32,
    pub focus: Option<Focus>,
    /// The power button that is asking "really?".
    pub confirm: Option<Power>,
    pub user: String,
}

impl View {
    pub fn searching(&self) -> bool {
        !self.query.text().trim().is_empty()
    }

    pub fn layout(&self) -> Layout {
        // While loading there is nothing to head, so the message gets the whole space.
        layout(self.width, self.height, self.pins.len(), self.searching() || self.loading)
    }

    /// How many apps the scrolling list has.
    pub fn rows(&self) -> usize {
        if self.searching() { self.found.len() } else { self.apps.len() }
    }

    fn app_in_row(&self, row: usize) -> Option<usize> {
        if self.searching() { self.found.get(row).map(|f| f.app) } else { (row < self.apps.len()).then_some(row) }
    }

    /// The app a focus stands for.
    pub fn app_at(&self, focus: Focus) -> Option<usize> {
        match focus {
            Focus::Pinned(i) => self.pins.get(i).copied(),
            Focus::Row(i) => self.app_in_row(i),
            Focus::Button(_) => None,
        }
    }

    pub fn lines(&self) -> Lines {
        let searching = self.searching();
        Lines::new(self.rows(), |i| if searching { None } else { self.apps.get(i).map(|a| letter(&a.name)) })
    }

    pub fn shape(&self) -> Shape {
        let layout = self.layout();
        let seen = self.lines().whole(self.scroll, layout.list.h);
        Shape { pins: layout.cells, rows: self.rows(), seen: (seen.start, seen.end) }
    }

    /// Scrolls the list to the selected row, and keeps the scroll within the list.
    pub fn reveal(&mut self) {
        let (lines, view) = (self.lines(), self.layout().list.h);
        self.scroll = match self.focus {
            Some(Focus::Row(i)) => lines.reveal(self.scroll, view, i),
            _ => lines.clamp(self.scroll, view),
        };
    }

    pub fn scroll_by(&mut self, dy: f32) {
        self.scroll = self.lines().clamp(self.scroll + dy, self.layout().list.h);
    }

    /// The icons on screen right now, as app index and size.
    pub fn on_screen(&self) -> Vec<(usize, Size)> {
        let layout = self.layout();
        let pins = self.pins.iter().take(layout.cells).map(|&app| (app, Size::Large));
        let lines = self.lines();
        let rows = lines.visible(self.scroll, layout.list.h).filter_map(|(_, line)| match line {
            crate::layout::Line::App(row) => self.app_in_row(row).map(|app| (app, Size::Small)),
            _ => None,
        });
        pins.chain(rows).collect()
    }
}

const NAME: Style = Style::new(13.0, TEXT);
const HEAD: Style = Style::new(12.0, ACCENT).bold();
const NOTE: Style = Style::new(12.5, OVERLAY1).center();

pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    let l = v.layout();
    field(v, c, l.field);
    if let Some(r) = l.pinned_heading {
        c.text("Pinned", r.inset(10.0, 0.0), HEAD);
        if v.pins.is_empty() {
            c.text("Right-click an app to pin it here", l.grid, NOTE);
        }
        for (i, &app) in v.pins.iter().take(l.cells).enumerate() {
            cell(v, c, l.cell(i), i, app);
        }
    }
    if let Some(r) = l.list_heading {
        c.text("All apps", r.inset(10.0, 0.0), HEAD);
    }
    list(v, c, l.list);
    footer(v, c, l.footer);
}

fn field(v: &View, c: &Canvas, r: Rect) {
    c.fill(r, RADIUS_SMALL, MANTLE);
    c.outline(r, RADIUS_SMALL, SURFACE1);
    let mut inside = r.inset(4.0, 0.0);
    c.glyph('\u{f002}', inside.take_left(34.0), 13.0, OVERLAY1);
    inside.take_right(8.0);
    if v.query.is_empty() {
        // Clear of the caret, which the field would otherwise draw across the first letter.
        c.text("Search apps", Rect { x: inside.x + 5.0, ..inside }, Style::new(14.0, OVERLAY0));
    }
    v.query.draw(c, inside, 14.0, "", true);
}

/// The background of something that can be selected.
fn backdrop(v: &View, c: &Canvas, id: Id, r: Rect) {
    c.hit(id, r);
    let selected = v.focus.is_some_and(|f| id_of(f) == id);
    if c.is_pressed(id) {
        c.fill(r, RADIUS_SMALL, SURFACE1);
    } else if selected {
        c.fill(r, RADIUS_SMALL, SURFACE0);
    } else if c.is_hover(id) {
        c.fill(r, RADIUS_SMALL, SURFACE0.alpha(0.65));
    }
    if selected {
        c.outline(r, RADIUS_SMALL, ACCENT);
    }
}

/// The icon, or a tile with the first letter until it is there.
fn icon(c: &Canvas, app: &Entry, size: Size, r: Rect) {
    let bitmap = match size {
        Size::Large => &app.large,
        Size::Small => &app.small,
    };
    let r = r.center(size.logical(), size.logical());
    match bitmap {
        Some(b) => c.bitmap(b, r, 1.0),
        None => {
            c.fill(r, RADIUS_SMALL, SURFACE1.alpha(0.6));
            let first = app.name.trim_start().chars().next().map(|f| f.to_uppercase().collect::<String>());
            let style = Style::new(size.logical() * 0.45, SUBTEXT0).bold().center();
            c.text(&first.unwrap_or_default(), r, style);
        }
    }
}

fn cell(v: &View, c: &Canvas, r: Rect, i: usize, app: usize) {
    let Some(app) = v.apps.get(app) else { return };
    backdrop(v, c, PINNED + i as Id, r.inset(1.0, 0.0));
    let mut inside = r.inset(4.0, 0.0);
    inside.take_top(6.0);
    icon(c, app, Size::Large, inside.take_top(32.0));
    inside.take_top(2.0);
    c.paragraph(&app.name, inside, Style::new(11.0, TEXT).center(), 2);
}

fn list(v: &View, c: &Canvas, view: Rect) {
    if v.rows() == 0 {
        let note = Rect { h: view.h.min(80.0), ..view };
        if v.loading {
            c.text("Loading apps…", note, NOTE);
        } else if v.searching() {
            c.text(&format!("No apps match “{}”", v.query.text().trim()), note.inset(20.0, 0.0), NOTE);
        } else {
            c.text("No apps found", note, NOTE);
        }
        return;
    }
    let lines = v.lines();
    let searching = v.searching();
    c.clipped(view, |c| {
        for (y, line) in lines.visible(v.scroll, view.h) {
            let y = (view.y + y - v.scroll).round();
            match line {
                crate::layout::Line::Letter(letter) => {
                    let r = Rect::new(view.x + 10.0, y + 4.0, 24.0, LETTER - 4.0);
                    c.text(letter.encode_utf8(&mut [0; 4]), r, Style::new(11.5, OVERLAY1).bold().center());
                }
                crate::layout::Line::App(row) => {
                    let Some(index) = v.app_in_row(row) else { continue };
                    let Some(app) = v.apps.get(index) else { continue };
                    let hits = if searching { v.found.get(row).map(|f| f.hits.as_slice()) } else { None };
                    let mut r = Rect::new(view.x, y, view.w - 6.0, ROW);
                    backdrop(v, c, LISTED + row as Id, r);
                    r.take_left(10.0);
                    icon(c, app, Size::Small, r.take_left(24.0));
                    r.take_left(12.0);
                    r.take_right(8.0);
                    c.text_marked(&app.name, r, NAME, hits.unwrap_or_default(), ACCENT);
                }
            }
        }
    });
    if lines.height > view.h + 0.5 && view.h > 0.0 {
        let h = (view.h * view.h / lines.height).max(24.0).min(view.h);
        let y = view.y + (view.h - h) * v.scroll / (lines.height - view.h);
        c.fill(Rect::new(view.right() - 3.0, y.round(), 3.0, h), 1.5, SURFACE1);
    }
}

fn footer(v: &View, c: &Canvas, r: Rect) {
    c.fill(Rect::new(r.x + 1.0, r.y, r.w - 2.0, 1.0), 0.0, SURFACE0);
    let mut r = r.inset(14.0, 0.0);
    r.x += 6.0;
    r.w -= 6.0;
    // Right to left, so the last in the row is the last in `ALL`.
    for p in Power::ALL.into_iter().rev() {
        let id = button_id(p);
        let selected = v.focus == Some(Focus::Button(p));
        let question = p.question().filter(|_| v.confirm == Some(p));
        let width = match (question, p) {
            (None, _) => 32.0,
            (Some(_), Power::ShutDown) => 100.0,
            (Some(_), _) => 82.0,
        };
        let slot = r.take_right(width);
        r.take_right(4.0);
        let button = slot.center(slot.w, 32.0);
        if let Some(question) = question {
            c.hit(id, button);
            let color = if p == Power::ShutDown { RED } else { PEACH };
            c.fill(button, RADIUS_SMALL, color);
            if selected || c.is_hover(id) {
                c.outline(button, RADIUS_SMALL, TEXT);
            }
            c.text(question, button, Style::new(12.0, CRUST).bold().center());
        } else {
            backdrop(v, c, id, button);
            let glyph = match p {
                Power::Lock => '\u{f023}',
                Power::Sleep => '\u{f186}',
                Power::Restart => '\u{f01e}',
                Power::ShutDown => '\u{f011}',
            };
            let color = if selected || c.is_hover(id) { TEXT } else { SUBTEXT0 };
            c.glyph(glyph, button, 15.0, color);
        }
    }
    let face = r.take_left(28.0).center(28.0, 28.0);
    c.fill(face, 14.0, SURFACE0);
    c.glyph('\u{f007}', face, 13.0, SUBTEXT0);
    r.take_left(10.0);
    r.take_right(10.0);
    c.text(&v.user, r, NAME);
}
