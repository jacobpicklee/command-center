//! The rows, the highlighted one and how far the list is scrolled.

use crate::answer::Item;

pub const VISIBLE: usize = 6;

#[derive(Default)]
pub struct List {
    pub items: Vec<Item>,
    pub selected: usize,
    /// The first row on screen.
    pub scroll: usize,
    /// False while no row is highlighted, see `Answer::settled`.
    pub settled: bool,
}

impl List {
    /// For a new query.
    pub fn reset(&mut self, items: Vec<Item>, settled: bool) {
        *self = List { items, selected: 0, scroll: 0, settled };
    }

    /// For news about the same query. The highlighted row and the row under the pointer (counted
    /// from the top of the screen) keep their places.
    pub fn update(&mut self, mut items: Vec<Item>, settled: bool, hover: Option<usize>) {
        let under_pointer = hover.map(|row| self.scroll + row);
        let highlighted = self.settled.then_some(self.selected);
        // The highlighted one goes last, so that it wins.
        for place in [under_pointer, highlighted].into_iter().flatten() {
            let Some(old) = self.items.get(place) else { continue };
            if let Some(now) = items.iter().position(|i| i.target == old.target) {
                let item = items.remove(now);
                items.insert(place.min(items.len()), item);
            }
        }
        if !self.settled {
            self.selected = 0;
        }
        self.items = items;
        self.settled |= settled;
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
        self.scroll = self.scroll.min(self.last_scroll());
    }

    fn last_scroll(&self) -> usize {
        self.items.len().saturating_sub(VISIBLE)
    }

    /// Up or down one row, going round at the ends.
    pub fn step(&mut self, down: bool) {
        let count = self.items.len();
        if count == 0 {
            return;
        }
        if self.settled {
            self.selected = (self.selected + if down { 1 } else { count - 1 }) % count;
        }
        self.settled = true;
        self.scroll =
            self.scroll.clamp(self.selected.saturating_sub(VISIBLE - 1), self.selected).min(self.last_scroll());
    }

    /// The wheel moves the view; the highlight stays on screen, under the pointer if it is on a row.
    pub fn scroll_by(&mut self, rows: i32, hover: Option<usize>) {
        let to = (self.scroll as i32 + rows).clamp(0, self.last_scroll() as i32) as usize;
        if to == self.scroll {
            return;
        }
        self.scroll = to;
        self.selected = match hover {
            Some(row) => to + row,
            None => self.selected.clamp(to, to + VISIBLE - 1),
        }
        .min(self.items.len().saturating_sub(1));
        self.settled = true;
    }

    pub fn select(&mut self, row: usize) {
        if self.scroll + row < self.items.len() {
            self.selected = self.scroll + row;
            self.settled = true;
        }
    }

    pub fn visible(&self) -> &[Item] {
        let end = (self.scroll + VISIBLE).min(self.items.len());
        self.items.get(self.scroll..end).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::answer::Target;

    fn items(names: &str) -> Vec<Item> {
        names
            .split_whitespace()
            .map(|n| Item { target: Target::Calc(n.into()), title: n.into(), hits: vec![], subtitle: "".into() })
            .collect()
    }
    fn names(list: &List) -> String {
        list.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>().join(" ")
    }
    fn new(names: &str, settled: bool) -> List {
        let mut list = List::default();
        list.reset(items(names), settled);
        list
    }

    #[test]
    fn arrows_go_round_and_keep_the_highlight_on_screen() {
        let mut l = new("a b c d e f g h", true);
        l.step(false);
        assert_eq!((l.selected, l.scroll), (7, 2));
        l.step(true);
        assert_eq!((l.selected, l.scroll), (0, 0));
        for _ in 0..6 {
            l.step(true);
        }
        assert_eq!((l.selected, l.scroll), (6, 1));
        assert_eq!(l.visible().len(), VISIBLE);
        let mut empty = new("", true);
        empty.step(true);
        empty.select(0);
        assert_eq!(empty.selected, 0);
    }

    #[test]
    fn files_arriving_below_move_nothing() {
        let mut l = new("app web", true);
        l.update(items("app file1 file2 web"), true, None);
        assert_eq!((names(&l).as_str(), l.selected), ("app file1 file2 web", 0));
    }

    #[test]
    fn a_chosen_row_stays_where_it_is() {
        let mut l = new("app web", true);
        l.step(true);
        l.update(items("app file1 file2 web"), true, None);
        assert_eq!((names(&l).as_str(), l.selected), ("app web file1 file2", 1));
    }

    #[test]
    fn the_row_under_the_pointer_stays_too() {
        let mut l = new("app web", true);
        l.update(items("app file web"), true, Some(1));
        assert_eq!(names(&l), "app web file");
    }

    #[test]
    fn without_a_highlight_files_take_the_top() {
        let mut l = new("web", false);
        l.update(items("file web"), true, None);
        assert_eq!((names(&l).as_str(), l.selected, l.settled), ("file web", 0, true));
        let mut chosen = new("web", false);
        chosen.step(true);
        chosen.update(items("file web"), true, None);
        assert_eq!((names(&chosen).as_str(), chosen.selected), ("web file", 0));
    }

    #[test]
    fn a_row_that_is_gone_is_not_kept() {
        let mut l = new("a b c", true);
        l.step(false);
        l.update(items("a"), true, Some(2));
        assert_eq!((names(&l).as_str(), l.selected), ("a", 0));
    }

    #[test]
    fn the_wheel_scrolls() {
        let mut l = new("a b c d e f g h", true);
        l.scroll_by(5, None);
        assert_eq!((l.scroll, l.selected), (2, 2));
        l.scroll_by(-1, Some(3));
        assert_eq!((l.scroll, l.selected), (1, 4));
        l.scroll_by(-9, None);
        assert_eq!((l.scroll, l.selected), (0, 4));
    }
}
