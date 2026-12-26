//! Which entries match, which one is highlighted and how far the list is scrolled.

use crate::history::{Entry, Kind, Number};

pub const VISIBLE: usize = 7;

struct Item {
    entry: Entry,
    /// What typing is compared with.
    search: String,
}

#[derive(Default)]
pub struct List {
    items: Vec<Item>,
    /// Places in `items`.
    matches: Vec<usize>,
    words: Vec<String>,
    /// Places in `matches`: the highlighted row and the first one on screen.
    selected: usize,
    scroll: usize,
}

impl List {
    pub fn new(entries: Vec<Entry>) -> List {
        let item = |entry: Entry| {
            let search = match &entry.kind {
                Kind::Text(text) => text.to_lowercase(),
                Kind::Picture => "picture image".into(),
                Kind::Other => String::new(),
            };
            Item { entry, search }
        };
        let mut list = List { items: entries.into_iter().map(item).collect(), ..List::default() };
        list.find();
        list
    }

    /// Every word has to be in the entry, in any order.
    pub fn filter(&mut self, text: &str) {
        self.words = text.to_lowercase().split_whitespace().map(String::from).collect();
        (self.selected, self.scroll) = (0, 0);
        self.find();
    }

    fn find(&mut self) {
        let fits = |item: &Item| self.words.iter().all(|w| item.search.contains(w.as_str()));
        self.matches = (0..self.items.len()).filter(|&i| self.items.get(i).is_some_and(fits)).collect();
        self.selected = self.selected.min(self.matches.len().saturating_sub(1));
        self.scroll = self.scroll.min(self.last_scroll());
    }

    pub fn remove(&mut self, number: Number) {
        self.items.retain(|i| i.entry.number != number);
        self.find();
    }

    /// Nothing is in the history, whatever was typed.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn count(&self) -> usize {
        self.matches.len()
    }

    pub fn scroll(&self) -> usize {
        self.scroll
    }

    /// The highlighted row, counted from the first on screen.
    pub fn selected_row(&self) -> usize {
        self.selected - self.scroll.min(self.selected)
    }

    pub fn selected(&self) -> Option<Number> {
        self.at(self.selected)
    }

    /// A row on screen.
    pub fn row(&self, row: usize) -> Option<Number> {
        self.at(self.scroll + row)
    }

    fn at(&self, place: usize) -> Option<Number> {
        self.matches.get(place).and_then(|&i| self.items.get(i)).map(|i| i.entry.number)
    }

    pub fn visible(&self) -> impl Iterator<Item = &Entry> {
        self.matches.iter().skip(self.scroll).take(VISIBLE).filter_map(|&i| self.items.get(i)).map(|i| &i.entry)
    }

    fn last_scroll(&self) -> usize {
        self.matches.len().saturating_sub(VISIBLE)
    }

    /// Up or down one row, going round at the ends.
    pub fn step(&mut self, down: bool) {
        let count = self.matches.len();
        if count > 0 {
            self.selected = (self.selected + if down { 1 } else { count - 1 }) % count;
            self.scroll = self.scroll.clamp(self.selected.saturating_sub(VISIBLE - 1), self.selected);
        }
    }

    pub fn select_row(&mut self, row: usize) {
        if self.scroll + row < self.matches.len() {
            self.selected = self.scroll + row;
        }
    }

    /// The wheel moves the view, and the highlight stays on screen.
    pub fn scroll_by(&mut self, rows: i32) {
        self.scroll = (self.scroll as i32 + rows).clamp(0, self.last_scroll() as i32) as usize;
        self.selected = self.selected.clamp(self.scroll, self.scroll + VISIBLE - 1);
        self.selected = self.selected.min(self.matches.len().saturating_sub(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(count: usize) -> List {
        let kind = |i| if i == 2 { Kind::Picture } else { Kind::Text(format!("Entry Number {i}")) };
        List::new((0..count).map(|number| Entry { number, kind: kind(number), time: 0 }).collect())
    }

    #[test]
    fn words_match_in_any_order_and_case() {
        let mut l = list(12);
        l.step(true);
        l.filter("NUMBER 1");
        let found: Vec<_> = l.visible().map(|e| e.number).collect();
        assert_eq!(found, [1, 10, 11]);
        assert_eq!(l.selected(), Some(1), "back at the top");
        l.filter(" image ");
        assert_eq!((l.count(), l.selected()), (1, Some(2)));
        l.filter("nothing");
        assert_eq!((l.count(), l.selected(), l.is_empty()), (0, None, false));
        l.step(true);
        l.scroll_by(3);
        l.select_row(0);
        l.filter("");
        assert_eq!(l.count(), 12);
    }

    #[test]
    fn stepping_scrolls_and_goes_round() {
        let mut l = list(10);
        l.step(false);
        assert_eq!((l.selected(), l.scroll(), l.selected_row()), (Some(9), 3, 6));
        l.step(true);
        assert_eq!((l.selected(), l.scroll()), (Some(0), 0));
        (0..VISIBLE).for_each(|_| l.step(true));
        assert_eq!((l.selected(), l.scroll()), (Some(7), 1));
    }

    #[test]
    fn deleting_keeps_the_place() {
        let mut l = list(10);
        l.step(true);
        l.remove(1);
        assert_eq!(l.selected(), Some(2), "the next one moves up");
        l.step(false);
        l.step(false);
        assert_eq!((l.selected(), l.scroll()), (Some(9), 2));
        l.remove(9);
        assert_eq!((l.selected(), l.scroll()), (Some(8), 1));
        (0..10).for_each(|n| l.remove(n));
        assert!(l.is_empty() && l.selected().is_none());
    }

    #[test]
    fn the_wheel_keeps_the_highlight_on_screen() {
        let mut l = list(10);
        l.scroll_by(2);
        assert_eq!((l.scroll(), l.selected_row()), (2, 0));
        l.scroll_by(50);
        assert_eq!(l.row(VISIBLE - 1), Some(9));
        l.scroll_by(-50);
        assert_eq!((l.scroll(), l.selected_row()), (0, 3));
        (0..3).for_each(|_| l.step(false));
        l.step(false);
        l.scroll_by(-50);
        assert_eq!((l.scroll(), l.selected_row()), (0, 6), "pushed up by the lower edge");
        assert_eq!(l.row(50), None);
    }
}
