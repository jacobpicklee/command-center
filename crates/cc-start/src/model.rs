//! Which apps show where: the order of the list, the pins and the search. No drawing, no Windows.

use cc_core::Bitmap;

/// The most pins the grid shows: six columns, three rows.
pub const PIN_LIMIT: usize = 18;
/// How far the most used apps fill the grid up while there are no pins of its own.
const SUGGESTED: usize = 12;

/// One installed app, as far as the panel cares.
#[derive(Clone, Default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// For the pinned grid (32 px) and the list (24 px). Loaded only while on screen.
    pub large: Option<Bitmap>,
    pub small: Option<Bitmap>,
    /// Which sizes were already asked for, so a missing icon is not asked for again.
    pub tried: u8,
}

impl Entry {
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Entry {
        Entry { id: id.into(), name: name.into(), ..Default::default() }
    }
}

/// The heading an app is listed under: `#` for digits and symbols, `A` to `Z`, `…` for other scripts.
pub fn letter(name: &str) -> char {
    match name.trim_start().chars().next() {
        Some(c) if c.is_ascii_alphabetic() => c.to_ascii_uppercase(),
        Some(c) if c.is_alphabetic() => '…',
        _ => '#',
    }
}

/// Sorts for the "All apps" list, so that every letter's apps are together.
pub fn sort(apps: &mut [Entry]) {
    apps.sort_by_cached_key(|a| {
        let group = match letter(&a.name) {
            '#' => 0,
            '…' => 2,
            _ => 1,
        };
        (group, a.name.trim_start().to_lowercase(), a.id.clone())
    });
}

/// What the pinned grid shows, as ids. `start_pins` wins; while it is empty, the dock pins and then
/// the most used apps. Apps that are not installed are left out here and stay in the config.
pub fn pinned(
    start_pins: &[String],
    dock_pins: &[String],
    most_used: &[String],
    installed: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut shown: Vec<String> = Vec::new();
    let mut add = |id: &String, limit: usize| {
        if shown.len() < limit && !shown.contains(id) && installed(id) {
            shown.push(id.clone());
        }
    };
    if start_pins.is_empty() {
        dock_pins.iter().for_each(|id| add(id, PIN_LIMIT));
        most_used.iter().for_each(|id| add(id, SUGGESTED));
    } else {
        start_pins.iter().for_each(|id| add(id, PIN_LIMIT));
    }
    shown
}

/// The new `start_pins` after pinning `id`. With no pins of its own yet, it starts from what the grid shows.
pub fn pin(start_pins: &[String], shown: &[String], id: &str) -> Vec<String> {
    let mut pins = own(start_pins, shown);
    if !pins.iter().any(|p| p == id) {
        pins.push(id.to_owned());
    }
    pins
}

pub fn unpin(start_pins: &[String], shown: &[String], id: &str) -> Vec<String> {
    let mut pins = own(start_pins, shown);
    pins.retain(|p| p != id);
    // An empty list means "no choice made yet". One blank entry, which no app has, means "nothing".
    if pins.is_empty() {
        pins.push(String::new());
    }
    pins
}

fn own(start_pins: &[String], shown: &[String]) -> Vec<String> {
    let base = if start_pins.is_empty() { shown } else { start_pins };
    base.iter().filter(|p| !p.is_empty()).cloned().collect()
}

pub fn toggle_dock(dock_pins: &mut Vec<String>, id: &str) {
    match dock_pins.iter().any(|p| p == id) {
        true => dock_pins.retain(|p| p != id),
        false => dock_pins.push(id.to_owned()),
    }
}

/// A search result: an index into the apps, and the characters of its name that matched.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub app: usize,
    pub hits: Vec<usize>,
}

/// Best first: the whole name, then the start of the name, then the start of a word, then anything
/// `cc_apps::fuzzy` accepts. Among equals, what gets opened more wins.
pub fn search(apps: &[Entry], query: &str, boost: impl Fn(&str) -> i32) -> Vec<Found> {
    let query = query.trim();
    let wanted: Vec<char> = query.chars().map(lower).collect();
    if wanted.is_empty() {
        return Vec::new();
    }
    let mut ranked: Vec<((u8, i32, i32), usize, Found)> = Vec::new();
    for (app, entry) in apps.iter().enumerate() {
        let name: Vec<char> = entry.name.chars().collect();
        let starts =
            |at: usize| name.len() >= at + wanted.len() && name[at..].iter().zip(&wanted).all(|(&n, &w)| lower(n) == w);
        let fuzzy = cc_apps::fuzzy(query, &entry.name);
        let word = (1..name.len()).find(|&i| starts_word(&name, i) && starts(i));
        let (tier, at) = match word {
            _ if starts(0) => (if name.len() == wanted.len() { 3 } else { 2 }, Some(0)),
            Some(at) => (1, Some(at)),
            None => (0, None),
        };
        let (hits, score) = match (at, fuzzy) {
            (Some(at), f) => ((at..at + wanted.len()).collect(), f.map_or(0, |f| f.score)),
            (None, Some(f)) => (f.hits, f.score),
            (None, None) => continue,
        };
        let used = boost(&entry.id);
        let order = if tier > 0 { (tier, used, score) } else { (tier, score + used, 0) };
        ranked.push((order, name.len(), Found { app, hits }));
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.app.cmp(&b.2.app)));
    ranked.into_iter().map(|r| r.2).collect()
}

/// One `char` for one `char`, so the indices stay true.
fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn starts_word(name: &[char], i: usize) -> bool {
    let (before, here) = (name[i - 1], name[i]);
    !before.is_alphanumeric() && here.is_alphanumeric() || before.is_lowercase() && here.is_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn apps(names: &[&str]) -> Vec<Entry> {
        let mut apps: Vec<Entry> = names.iter().map(|n| Entry::new(*n, *n)).collect();
        sort(&mut apps);
        apps
    }
    fn names(apps: &[Entry], found: &[Found]) -> Vec<String> {
        found.iter().map(|f| apps[f.app].name.clone()).collect()
    }
    fn ids(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn letters_keep_their_apps_together() {
        let apps = apps(&["zed", "Éditeur", "7-Zip", "apple", "メモ帳", "{odd}", "  Bench", "Beta", "🚀 Launch"]);
        let letters: String = apps.iter().map(|a| letter(&a.name)).collect();
        assert_eq!(letters, "###ABBZ……");
        assert_eq!(letter(""), '#');
    }

    #[test]
    fn prefix_beats_the_middle_and_usage_breaks_ties() {
        let apps = apps(&["Code Writer", "Visual Studio Code", "Codec Tweaks", "Xcode Helper", "VLC media player"]);
        let none = |_: &str| 0;
        let found = names(&apps, &search(&apps, "code", none));
        assert_eq!(found, ["Code Writer", "Codec Tweaks", "Visual Studio Code", "Xcode Helper"]);
        let used = |id: &str| if id == "Codec Tweaks" { 30 } else { 0 };
        assert_eq!(names(&apps, &search(&apps, "code", used))[0], "Codec Tweaks");
        // Usage never lifts a match in the middle over a prefix.
        let used = |id: &str| if id == "Xcode Helper" { 60 } else { 0 };
        assert_eq!(names(&apps, &search(&apps, "code", used))[3], "Xcode Helper");
        assert_eq!(names(&apps, &search(&apps, "vsc", none))[0], "Visual Studio Code");
        assert!(search(&apps, "qqq", none).is_empty());
        assert!(search(&apps, "   ", none).is_empty());
    }

    #[test]
    fn hits_point_at_the_matched_characters() {
        let apps = apps(&["Visual Studio Code", "Windows PowerShell", "メモ帳"]);
        let hits = |q| search(&apps, q, |_| 0)[0].hits.clone();
        assert_eq!(hits("stud"), [7, 8, 9, 10]);
        assert_eq!(hits("SHELL"), [13, 14, 15, 16, 17]);
        assert_eq!(hits("モ"), [1]);
    }

    #[test]
    fn pins_fall_back_to_dock_and_usage() {
        let here = |id: &str| id != "gone";
        let dock = ids(&["a", "gone", "b"]);
        let used = ids(&["b", "c"]);
        assert_eq!(pinned(&[], &dock, &used, here), ["a", "b", "c"]);
        assert_eq!(pinned(&ids(&["c", "gone", "c", "a"]), &dock, &used, here), ["c", "a"]);
        assert!(pinned(&[], &[], &[], here).is_empty());
        let many: Vec<String> = (0..40).map(|i| i.to_string()).collect();
        assert_eq!(pinned(&many, &[], &[], here).len(), PIN_LIMIT);
        assert_eq!(pinned(&[], &[], &many, here).len(), SUGGESTED);
        assert_eq!(pinned(&[], &many, &[], here).len(), PIN_LIMIT);
    }

    #[test]
    fn the_first_edit_starts_from_the_grid() {
        let shown = ids(&["a", "b"]);
        assert_eq!(pin(&[], &shown, "c"), ["a", "b", "c"]);
        assert_eq!(unpin(&[], &shown, "a"), ["b"]);
        // Uninstalled pins are not shown, but they stay.
        let own = ids(&["gone", "a"]);
        assert_eq!(pin(&own, &ids(&["a"]), "b"), ["gone", "a", "b"]);
        assert_eq!(pin(&own, &ids(&["a"]), "a"), ["gone", "a"]);
        assert_eq!(unpin(&own, &ids(&["a"]), "a"), ["gone"]);
    }

    #[test]
    fn unpinning_everything_stays_empty() {
        let pins = unpin(&ids(&["a"]), &ids(&["a"]), "a");
        assert_eq!(pins, [""]);
        assert!(pinned(&pins, &ids(&["d"]), &ids(&["m"]), |id| !id.is_empty()).is_empty());
        assert_eq!(pin(&pins, &[], "b"), ["b"]);
    }

    #[test]
    fn dock_pins_toggle() {
        let mut dock = ids(&["a"]);
        toggle_dock(&mut dock, "b");
        assert_eq!(dock, ["a", "b"]);
        toggle_dock(&mut dock, "a");
        assert_eq!(dock, ["b"]);
    }
}
