//! Where things are in the panel, and how the app list scrolls. Logical pixels, no drawing.

use cc_core::Rect;
use std::ops::Range;

pub const WIDTH: f32 = 520.0;
pub const HEIGHT: f32 = 600.0;
/// Between the panel and the work area's bottom edge, and at least this much to its other edges.
pub const GAP: f32 = 8.0;

pub const COLUMNS: usize = 6;
pub const ROW: f32 = 36.0;
pub const LETTER: f32 = 24.0;
const PAD: f32 = 14.0;
const FIELD: f32 = 40.0;
const HEADING: f32 = 28.0;
pub const CELL: f32 = 72.0;
const HINT: f32 = 36.0;
const FOOTER: f32 = 52.0;
/// The pinned grid gives up rows on a short screen before the list gets smaller than this.
const LEAST_LIST: f32 = 3.0 * ROW;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub field: Rect,
    /// The "Pinned" heading and what is under it: the grid, or a hint when nothing is pinned.
    pub pinned_heading: Option<Rect>,
    pub grid: Rect,
    /// How many pins fit.
    pub cells: usize,
    pub list_heading: Option<Rect>,
    /// The scrolling part: all apps, or the search results.
    pub list: Rect,
    pub footer: Rect,
}

/// The panel's height when there is `room` for it.
pub fn height(room: f32) -> f32 {
    HEIGHT.min(room)
}

pub fn layout(width: f32, height: f32, pins: usize, searching: bool) -> Layout {
    let mut r = Rect::new(0.0, 0.0, width, height);
    let footer = r.take_bottom(FOOTER);
    let mut r = r.inset(PAD, 0.0);
    r.take_top(PAD);
    let field = r.take_top(FIELD);
    r.take_top(8.0);
    r.take_bottom(4.0);
    let mut layout =
        Layout { field, pinned_heading: None, grid: Rect::default(), cells: 0, list_heading: None, list: r, footer };
    if searching {
        return layout;
    }
    let room = r.h - 2.0 * HEADING - LEAST_LIST - 4.0;
    let fit = ((room / CELL).floor().max(0.0) as usize).min(3);
    let rows = pins.div_ceil(COLUMNS).min(fit);
    let under = if pins == 0 { HINT } else { rows as f32 * CELL };
    if (pins == 0 && room >= HINT) || rows > 0 {
        layout.pinned_heading = Some(r.take_top(HEADING));
        layout.grid = r.take_top(under);
        layout.cells = pins.min(rows * COLUMNS);
        r.take_top(4.0);
    }
    layout.list_heading = Some(r.take_top(HEADING));
    layout.list = r;
    layout
}

impl Layout {
    /// The `i`th pin's cell.
    pub fn cell(&self, i: usize) -> Rect {
        let w = self.grid.w / COLUMNS as f32;
        let (column, row) = ((i % COLUMNS) as f32, (i / COLUMNS) as f32);
        Rect::new(self.grid.x + column * w, self.grid.y + row * CELL, w, CELL)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Line {
    Letter(char),
    /// Position in the list, counting apps only.
    App(usize),
}

/// The list from top to bottom, before scrolling.
#[derive(Debug, Default)]
pub struct Lines {
    pub items: Vec<(f32, Line)>,
    pub height: f32,
}

impl Lines {
    /// `letters` has one per app, in list order. Search results have none.
    pub fn new(apps: usize, letters: impl Fn(usize) -> Option<char>) -> Lines {
        let mut lines = Lines::default();
        let mut last = None;
        for i in 0..apps {
            let letter = letters(i);
            if letter.is_some() && letter != last {
                lines.push(Line::Letter(letter.unwrap_or('#')), LETTER);
                last = letter;
            }
            lines.push(Line::App(i), ROW);
        }
        lines
    }

    fn push(&mut self, line: Line, height: f32) {
        self.items.push((self.height, line));
        self.height += height;
    }

    fn top(&self, app: usize) -> Option<(usize, f32)> {
        self.items.iter().enumerate().find(|(_, (_, l))| *l == Line::App(app)).map(|(i, (y, _))| (i, *y))
    }

    pub fn clamp(&self, scroll: f32, view: f32) -> f32 {
        scroll.min(self.height - view).max(0.0)
    }

    /// Scrolls no further than needed to show the app, and its letter when it is the first under it.
    pub fn reveal(&self, scroll: f32, view: f32, app: usize) -> f32 {
        let Some((i, y)) = self.top(app) else { return scroll };
        let above = match i.checked_sub(1).and_then(|p| self.items.get(p)) {
            Some((top, Line::Letter(_))) => *top,
            _ => y,
        };
        let scroll = if above < scroll {
            above
        } else if y + ROW > scroll + view {
            y + ROW - view
        } else {
            scroll
        };
        self.clamp(scroll, view)
    }

    /// The apps that are wholly in view, or at least one if the view is tiny.
    pub fn whole(&self, scroll: f32, view: f32) -> Range<usize> {
        let mut apps = self.items.iter().filter_map(|(y, l)| match l {
            Line::App(i) if *y >= scroll - 0.5 && y + ROW <= scroll + view + 0.5 => Some(*i),
            _ => None,
        });
        match apps.next() {
            Some(first) => first..apps.next_back().unwrap_or(first) + 1,
            None => 0..0,
        }
    }

    /// Every line with at least a pixel in view.
    pub fn visible(&self, scroll: f32, view: f32) -> impl Iterator<Item = (f32, Line)> + '_ {
        let end = |line: &Line| if matches!(line, Line::App(_)) { ROW } else { LETTER };
        self.items.iter().copied().filter(move |(y, l)| y + end(l) > scroll && *y < scroll + view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two apps under A, one under B, three under C.
    fn lines() -> Lines {
        let letters = ['A', 'A', 'B', 'C', 'C', 'C'];
        Lines::new(letters.len(), |i| Some(letters[i]))
    }

    #[test]
    fn everything_stacks_inside_the_panel() {
        for pins in [0, 1, 6, 7, 18, 30] {
            let l = layout(WIDTH, HEIGHT, pins, false);
            let heading = l.list_heading.unwrap();
            assert!(l.field.bottom() < l.grid.y || pins == 0);
            assert!(l.grid.bottom() <= heading.y);
            assert_eq!(heading.bottom(), l.list.y);
            assert!(l.list.bottom() <= l.footer.y && l.footer.bottom() == HEIGHT);
            assert!(l.list.h >= LEAST_LIST, "{pins} pins leave {}", l.list.h);
            assert_eq!(l.cells, pins.min(PINS));
        }
    }
    const PINS: usize = 3 * COLUMNS;

    #[test]
    fn short_screens_show_fewer_pins() {
        let cells = |h: f32| layout(WIDTH, h, 18, false).cells;
        assert_eq!((cells(600.0), cells(500.0), cells(400.0), cells(300.0)), (18, 12, 6, 0));
        for h in [200.0, 300.0, 400.0, 600.0] {
            let l = layout(WIDTH, h, 18, false);
            assert!(l.list.h >= 0.0 && l.list.bottom() <= h);
        }
        assert_eq!(height(400.0), 400.0);
        assert_eq!(height(2000.0), HEIGHT);
    }

    #[test]
    fn searching_gives_the_list_everything() {
        let l = layout(WIDTH, HEIGHT, 18, true);
        assert_eq!((l.cells, l.pinned_heading, l.list_heading), (0, None, None));
        assert!(l.list.h > 450.0);
    }

    #[test]
    fn revealing_scrolls_only_as_far_as_needed() {
        let lines = lines();
        assert_eq!(lines.height, 3.0 * LETTER + 6.0 * ROW);
        let view = 80.0;
        assert_eq!(lines.reveal(0.0, view, 0), 0.0);
        let down = lines.reveal(0.0, view, 1);
        assert_eq!(down, LETTER + 2.0 * ROW - view);
        assert_eq!(lines.reveal(down, view, 1), down);
        let end = lines.reveal(0.0, view, 5);
        assert_eq!(end, lines.height - view);
        // Going back up to the first app of a letter shows the letter too.
        let c = lines.reveal(end, view, 3);
        assert_eq!(c, 2.0 * LETTER + 3.0 * ROW);
        assert_eq!(lines.reveal(end, view, 0), 0.0);
        assert_eq!(lines.clamp(-50.0, view), 0.0);
        assert_eq!(lines.clamp(9000.0, view), lines.height - view);
        assert_eq!(lines.clamp(9000.0, 9000.0), 0.0);
    }

    #[test]
    fn knows_what_is_in_view() {
        let lines = lines();
        assert_eq!(lines.whole(0.0, 100.0), 0..2);
        assert_eq!(lines.visible(0.0, 100.0).count(), 4);
        assert_eq!(lines.whole(lines.height - 100.0, 100.0), 4..6);
        assert_eq!(lines.whole(0.0, 0.0), 0..0);
        assert_eq!(Lines::default().whole(0.0, 100.0), 0..0);
        assert_eq!(Lines::new(3, |_| None).height, 3.0 * ROW);
    }
}
