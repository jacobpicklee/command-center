//! Which windows there are, which of them match what was typed, and which one is selected.

/// Which icon a window has: its app's, or its own if we do not know the app.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconKey {
    App(String),
    Window(isize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub hwnd: isize,
    /// Without the app's name.
    pub title: String,
    pub app: String,
    pub icon: IconKey,
}

struct Found {
    index: usize,
    /// The characters of the title that match.
    hits: Vec<usize>,
}

/// Never reorders while it exists, so that nothing moves away from under the user.
pub struct List {
    all: Vec<Entry>,
    query: String,
    found: Vec<Found>,
    selected: usize,
    /// The place in `all` that is selected at first.
    home: usize,
}

impl List {
    /// `all` has the last used window first. `in_front` is the window with the focus.
    pub fn new(all: Vec<Entry>, in_front: Option<isize>, back: bool) -> List {
        let last = all.len().saturating_sub(1);
        // From the desktop, the last used window is the one to go to.
        let next = all.first().is_some_and(|e| Some(e.hwnd) == in_front) as usize;
        let home = if back { last } else { next.min(last) };
        let mut list = List { all, query: String::new(), found: Vec::new(), selected: 0, home };
        list.filter("");
        list
    }

    pub fn all(&self) -> &[Entry] {
        &self.all
    }

    /// What to show, with the characters of the title that match.
    pub fn found(&self) -> impl Iterator<Item = (&Entry, &[usize])> {
        self.found.iter().filter_map(|f| Some((self.all.get(f.index)?, &*f.hits)))
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn get(&self, place: usize) -> Option<&Entry> {
        self.all.get(self.found.get(place)?.index)
    }

    /// Whether there is such a place.
    pub fn select(&mut self, place: usize) -> bool {
        let there = place < self.found.len();
        if there {
            self.selected = place;
        }
        there
    }

    /// To the next one, or the one before. Goes on at the other end if it may `wrap`.
    pub fn step(&mut self, forward: bool, wrap: bool) {
        let Some(last) = self.found.len().checked_sub(1) else { return };
        self.selected = match (forward, self.selected) {
            (true, at) if at < last => at + 1,
            (true, _) if wrap => 0,
            (false, 0) if wrap => last,
            (false, at) if at > 0 => at - 1,
            (_, at) => at,
        };
    }

    pub fn filter(&mut self, query: &str) {
        self.query = query.to_string();
        self.search();
        self.selected = if query.trim().is_empty() { self.home.min(self.found.len().saturating_sub(1)) } else { 0 };
    }

    /// Takes over what the windows are now. Those that are new go to the end.
    pub fn update(&mut self, mut now: Vec<Entry>) {
        let selected = self.get(self.selected).map(|e| e.hwnd);
        let place = |e: &Entry| self.all.iter().position(|old| old.hwnd == e.hwnd).unwrap_or(usize::MAX);
        now.sort_by_cached_key(place);
        self.all = now;
        self.search();
        let same = self.found().position(|(e, _)| Some(e.hwnd) == selected);
        self.selected = same.unwrap_or(self.selected).min(self.found.len().saturating_sub(1));
    }

    fn search(&mut self) {
        let found = self.all.iter().enumerate();
        self.found = found
            .filter_map(|(index, e)| Some(Found { index, hits: matches(&self.query, &e.title, &e.app)? }))
            .collect();
    }
}

/// Every word has to be somewhere in the title or the app's name.
fn matches(query: &str, title: &str, app: &str) -> Option<Vec<usize>> {
    let lower = |text: &str| text.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect::<Vec<char>>();
    let (title, app) = (lower(title), lower(app));
    let mut hits = Vec::new();
    for word in query.split_whitespace().map(lower) {
        let find = |text: &[char]| text.windows(word.len()).position(|part| part == word);
        match find(&title) {
            Some(at) => hits.extend(at..at + word.len()),
            None => drop(find(&app)?),
        }
    }
    Some(hits)
}

/// Most programs put their name at the end of the title, which the icon says already.
pub fn short_title(title: &str, app: &str) -> String {
    // Some hide marks in it that have no width, even in their own name.
    let unseen = |c: char| {
        c.is_control() || matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}' | '\u{FEFF}')
    };
    let title: String = title.chars().filter(|&c| !unseen(c)).collect();
    let title = title.trim();
    for dash in ['-', '–', '—'] {
        let end = format!(" {dash} {app}");
        if let Some(at) = title.len().checked_sub(end.len())
            && title.get(at..).is_some_and(|t| t.eq_ignore_ascii_case(&end))
            && let Some(rest) = title.get(..at)
            && !app.is_empty()
            && !rest.trim().is_empty()
        {
            return rest.trim().to_string();
        }
    }
    title.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(hwnd: isize, title: &str, app: &str) -> Entry {
        Entry { hwnd, title: title.into(), app: app.into(), icon: IconKey::Window(hwnd) }
    }
    fn windows(numbers: &[isize]) -> Vec<Entry> {
        numbers.iter().map(|&n| entry(n, &format!("window {n}"), "App")).collect()
    }
    fn shown(list: &List) -> Vec<isize> {
        list.found().map(|(e, _)| e.hwnd).collect()
    }
    fn chosen(list: &List) -> Option<isize> {
        list.get(list.selected()).map(|e| e.hwnd)
    }

    #[test]
    fn the_previous_window_is_selected_first() {
        assert_eq!(chosen(&List::new(windows(&[1, 2, 3]), Some(1), false)), Some(2));
        assert_eq!(chosen(&List::new(windows(&[1, 2, 3]), Some(1), true)), Some(3));
        assert_eq!(chosen(&List::new(windows(&[1, 2, 3]), None, false)), Some(1), "from the desktop");
        assert_eq!(chosen(&List::new(windows(&[1]), Some(1), false)), Some(1));
        assert_eq!(chosen(&List::new(vec![], Some(1), false)), None);
        assert_eq!(chosen(&List::new(vec![], None, true)), None);
    }

    #[test]
    fn stepping_around() {
        let mut list = List::new(windows(&[1, 2, 3]), Some(1), false);
        let mut go = |forward, wrap| {
            list.step(forward, wrap);
            chosen(&list)
        };
        assert_eq!([go(true, true), go(true, false), go(true, true)], [Some(3), Some(3), Some(1)]);
        assert_eq!([go(false, false), go(false, true), go(false, true)], [Some(1), Some(3), Some(2)]);
        let mut none = List::new(vec![], None, false);
        none.step(true, true);
        assert_eq!((none.selected(), none.select(0)), (0, false));
        assert!(list.select(2) && !list.select(3));
        assert_eq!(chosen(&list), Some(3));
    }

    #[test]
    fn typing_filters_by_title_and_app() {
        let all = vec![
            entry(1, "Weather for the weekend", "Microsoft Edge"),
            entry(2, "Downloads", "File Explorer"),
            entry(3, "Two WEEKS of notes.txt", "Notepad"),
        ];
        let mut list = List::new(all, Some(1), false);
        list.filter("wee");
        assert_eq!((shown(&list), chosen(&list)), (vec![1, 3], Some(1)));
        let hits: Vec<_> = list.found().map(|(_, hits)| hits.to_vec()).collect();
        assert_eq!(hits, [[16, 17, 18], [4, 5, 6]]);
        list.filter("notepad wee");
        assert_eq!(shown(&list), [3]);
        list.filter("explorer");
        assert_eq!(list.found().next().map(|(e, hits)| (e.hwnd, hits.len())), Some((2, 0)));
        list.filter("nothing like that");
        assert_eq!((list.found().count(), chosen(&list)), (0, None));
        list.filter(" ");
        assert_eq!((list.found().count(), chosen(&list)), (3, Some(2)), "as at the start");
    }

    #[test]
    fn windows_come_and_go() {
        let mut list = List::new(windows(&[1, 2, 3, 4]), Some(1), false);
        list.select(2);
        // Another order now, one is gone and one is new.
        list.update(windows(&[4, 9, 3, 1]));
        assert_eq!((shown(&list), chosen(&list)), (vec![1, 3, 4, 9], Some(3)));
        list.update(windows(&[1, 4, 9]));
        assert_eq!(chosen(&list), Some(4), "the next one moves up");
        list.update(windows(&[1]));
        assert_eq!(chosen(&list), Some(1));
        list.update(vec![]);
        assert_eq!(chosen(&list), None);
        list.filter("window 7");
        list.update(windows(&[1, 7]));
        assert_eq!((shown(&list), chosen(&list)), (vec![7], Some(7)), "the filter stays");
    }

    #[test]
    fn titles_lose_the_name_of_the_app() {
        assert_eq!(short_title("Downloads - File Explorer", "File Explorer"), "Downloads");
        assert_eq!(short_title("A page - Personal - Microsoft\u{200B} Edge", "Microsoft Edge"), "A page - Personal");
        assert_eq!(short_title("a – b — notepad", "Notepad"), "a – b");
        assert_eq!(short_title("Discord", "Discord"), "Discord");
        assert_eq!(short_title(" - Discord", "Discord"), "- Discord");
        assert_eq!(short_title("Top 10 of Notepad", "Notepad"), "Top 10 of Notepad");
        assert_eq!(short_title("über - ", ""), "über -");
        assert_eq!(short_title("ünï", "ab"), "ünï");
        assert_eq!(short_title("two\r\nlines", "x"), "twolines");
    }
}
