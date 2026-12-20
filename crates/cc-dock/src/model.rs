//! What is on the dock and what a click does, as plain data.

/// What makes two windows the same app.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Key {
    /// An app id from the catalog, as stored in the pins.
    App(String),
    /// A window the catalog does not know: its AUMID, else its exe path, in lower case.
    Other(String),
}

/// A running app.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group {
    pub key: Key,
    /// In order of appearance.
    pub windows: Vec<isize>,
}

/// Groups `windows` (in order of appearance) by app. An app keeps its place among the running ones
/// while it has windows, also when the catalog has just told us its real name. New ones go last.
pub fn regroup(old: &[Group], windows: impl IntoIterator<Item = (Key, isize)>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (key, window) in windows {
        match groups.iter_mut().find(|g| g.key == key) {
            Some(group) => group.windows.push(window),
            None => groups.push(Group { key, windows: vec![window] }),
        }
    }
    let place = |g: &Group| {
        let before = |o: &Group| o.key == g.key || o.windows.iter().any(|w| g.windows.contains(w));
        old.iter().position(before).unwrap_or(usize::MAX)
    };
    groups.sort_by_cached_key(place);
    groups
}

/// The dock from left to right: pins, then the other running apps. `installed` is false only for a pin
/// that is surely gone; it stays in the config and comes back with its app.
pub fn order(pins: &[String], groups: &[Group], installed: impl Fn(&str) -> bool) -> Vec<Key> {
    let mut keys: Vec<Key> = Vec::new();
    for id in pins {
        let key = Key::App(id.clone());
        if !keys.contains(&key) && (installed(id) || groups.iter().any(|g| g.key == key)) {
            keys.push(key);
        }
    }
    for group in groups {
        if !keys.contains(&group.key) {
            keys.push(group.key.clone());
        }
    }
    keys
}

/// The line under an icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Closed,
    Running,
    Active,
    Flashing,
}

pub fn mark(windows: &[isize], active: Option<isize>, flashing: impl Fn(isize) -> bool) -> Mark {
    if windows.is_empty() {
        Mark::Closed
    } else if windows.iter().any(|&w| flashing(w)) {
        Mark::Flashing
    } else if active.is_some_and(|a| windows.contains(&a)) {
        Mark::Active
    } else {
        Mark::Running
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Start,
    Activate(isize),
    Minimize(isize),
}

/// A left click on an app with these `windows`. `recent` has the last used window first.
pub fn click(windows: &[isize], active: Option<isize>, recent: &[isize]) -> Click {
    let here = active.and_then(|a| windows.iter().position(|&w| w == a));
    match (windows, here) {
        ([], _) => Click::Start,
        ([only], Some(_)) => Click::Minimize(*only),
        // In a fixed order, so that repeated clicks reach every window.
        (_, Some(i)) => Click::Activate(windows[(i + 1) % windows.len()]),
        ([first, ..], None) => Click::Activate(recent.iter().copied().find(|w| windows.contains(w)).unwrap_or(*first)),
    }
}

/// At most `max` characters, for menu rows.
pub fn cut(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let kept: String = text.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", kept.trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(id: &str) -> Key {
        Key::App(id.into())
    }
    fn other(exe: &str) -> Key {
        Key::Other(exe.into())
    }
    fn group(key: Key, windows: &[isize]) -> Group {
        Group { key, windows: windows.into() }
    }

    #[test]
    fn an_app_keeps_its_place_while_it_has_windows() {
        let groups = regroup(&[], [(app("a"), 1), (app("b"), 2), (app("a"), 3)]);
        assert_eq!(groups, [group(app("a"), &[1, 3]), group(app("b"), &[2])]);
        // The first window of `a` closes, and the remaining one is younger than `b`.
        let groups = regroup(&groups, [(app("b"), 2), (app("a"), 3), (app("c"), 4)]);
        assert_eq!(groups, [group(app("a"), &[3]), group(app("b"), &[2]), group(app("c"), &[4])]);
        // A splash screen gives way to the real window within one update.
        let groups = regroup(&groups, [(app("b"), 2), (app("c"), 4), (app("a"), 5)]);
        assert_eq!(groups[0], group(app("a"), &[5]));
        // Gone and back again counts as new.
        let groups = regroup(&groups, [(app("b"), 2), (app("c"), 4)]);
        let groups = regroup(&groups, [(app("b"), 2), (app("c"), 4), (app("a"), 6)]);
        assert_eq!(groups[2], group(app("a"), &[6]));
    }

    #[test]
    fn learning_the_real_apps_keeps_the_places() {
        let before = regroup(&[], [(other("x.exe"), 1), (other("y.exe"), 2), (other("z.exe"), 3)]);
        let after = regroup(&before, [(other("x.exe"), 1), (app("Y"), 2), (app("Z"), 3), (app("Y"), 4)]);
        assert_eq!(after, [group(other("x.exe"), &[1]), group(app("Y"), &[2, 4]), group(app("Z"), &[3])]);
    }

    #[test]
    fn windows_move_to_their_pin_once_the_catalog_is_there() {
        let pins = ["explorer".to_string(), "edge".to_string()];
        let before = regroup(&[], [(other("explorer.exe"), 1)]);
        assert_eq!(order(&pins, &before, |_| true), [app("explorer"), app("edge"), other("explorer.exe")]);
        let after = regroup(&before, [(app("explorer"), 1)]);
        assert_eq!(order(&pins, &after, |_| true), [app("explorer"), app("edge")]);
    }

    #[test]
    fn same_exe_name_is_not_the_same_app() {
        let (stable, phoenix) = (other(r"c:\u\discord\app-1\discord.exe"), other(r"c:\u\phoenix\app\discord.exe"));
        assert_eq!(regroup(&[], [(stable, 1), (phoenix, 2)]).len(), 2);
    }

    #[test]
    fn pins_come_first_in_the_users_order() {
        let pins = ["b", "gone", "a", "b", "gone but open"].map(String::from);
        let groups = [group(app("x"), &[1]), group(app("a"), &[2]), group(app("gone but open"), &[3])];
        let keys = order(&pins, &groups, |id| !id.starts_with("gone"));
        assert_eq!(keys, [app("b"), app("a"), app("gone but open"), app("x")]);
        assert_eq!(order(&[], &[], |_| true), []);
    }

    #[test]
    fn marks() {
        assert_eq!(mark(&[], Some(1), |_| true), Mark::Closed);
        assert_eq!(mark(&[1, 2], None, |_| false), Mark::Running);
        assert_eq!(mark(&[1, 2], Some(2), |_| false), Mark::Active);
        assert_eq!(mark(&[1, 2], Some(3), |_| false), Mark::Running);
        assert_eq!(mark(&[1, 2], Some(2), |w| w == 1), Mark::Flashing, "another window of the active app calls");
    }

    #[test]
    fn clicks() {
        assert_eq!(click(&[], Some(9), &[9]), Click::Start);
        assert_eq!(click(&[1], Some(9), &[9, 1]), Click::Activate(1));
        assert_eq!(click(&[1], None, &[]), Click::Activate(1));
        assert_eq!(click(&[1], Some(1), &[1]), Click::Minimize(1));
        assert_eq!(click(&[1, 2, 3], Some(9), &[9, 3, 1]), Click::Activate(3));
        assert_eq!(click(&[4, 5], None, &[]), Click::Activate(4));
    }

    #[test]
    fn repeated_clicks_reach_every_window() {
        let (windows, mut recent, mut active) = ([1, 2, 3, 4], vec![9, 3, 1], Some(9));
        let mut seen = Vec::new();
        for _ in 0..windows.len() {
            let Click::Activate(w) = click(&windows, active, &recent) else { panic!() };
            recent.retain(|&r| r != w);
            recent.insert(0, w);
            active = Some(w);
            seen.push(w);
        }
        assert_eq!(seen, [3, 4, 1, 2]);
    }

    #[test]
    fn long_titles_are_cut_between_characters() {
        assert_eq!(cut("short", 5), "short");
        assert_eq!(cut("a longer title", 9), "a longer…");
        assert_eq!(cut("ünïcödé ✓✓✓", 6), "ünïcö…");
    }
}
