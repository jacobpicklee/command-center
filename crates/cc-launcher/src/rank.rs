//! Which apps a query means. Pure, so it can be tested against the real catalog.
//!
//! Matches fall into tiers, and `Usage::boost` (0 to 60) is added on top. The gaps decide what habit
//! may overturn: nothing passes an exact name, heavy use lifts a word inside a name past a prefix.

use cc_apps::{App, fuzzy};
use std::path::Path;

pub const EXACT: i32 = 500;
pub const PREFIX: i32 = 400;
/// The query is the program's file name, as in `cmd` or `regedit`.
const EXE: i32 = 390;
/// A later word starts with the query: "edge" in "Microsoft Edge".
pub const WORD: i32 = 360;
/// Every letter starts a word: "vsc".
const INITIALS: i32 = 330;
/// Anything looser keeps the matcher's own score, below this.
const LOOSE: i32 = 199;

/// Programs that run other things, so their file name says little about the app.
const HOSTS: [&str; 10] =
    ["explorer", "cmd", "powershell", "rundll32", "control", "mmc", "chrome_proxy", "msedge_proxy", "msiexec", "setup"];

#[derive(Debug, PartialEq)]
pub struct Hit {
    pub index: usize,
    /// Tier plus boost.
    pub score: i32,
    /// Character positions in the name to mark.
    pub hits: Vec<usize>,
}

/// The query as it is compared: trimmed, lower case, one `char` for one `char`.
pub fn needle(query: &str) -> Vec<char> {
    query.trim().chars().map(lower).collect()
}

pub fn lower(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

fn starts_word(name: &[char], i: usize) -> bool {
    let Some(before) = i.checked_sub(1).map(|p| name[p]) else { return true };
    !before.is_alphanumeric()
        || (before.is_lowercase() && name[i].is_uppercase())
        || (before.is_alphabetic() && name[i].is_ascii_digit())
}

/// How well `name` answers the query, and which characters did.
pub fn matched(needle: &[char], name: &str) -> Option<(i32, Vec<usize>)> {
    if needle.is_empty() {
        return None;
    }
    let chars: Vec<char> = name.chars().collect();
    let at = |i: usize| chars.len() >= i + needle.len() && needle.iter().zip(&chars[i..]).all(|(&q, &c)| lower(c) == q);
    let run = |from: usize| (from..from + needle.len()).collect();
    if at(0) {
        let tier = if chars.len() == needle.len() { EXACT } else { PREFIX };
        return Some((tier, run(0)));
    }
    if let Some(i) = (1..chars.len()).find(|&i| starts_word(&chars, i) && at(i)) {
        return Some((WORD, run(i)));
    }
    let text: String = needle.iter().collect();
    let found = fuzzy(&text, name)?;
    let initials = found.hits.len() > 1 && found.hits.iter().all(|&i| i < chars.len() && starts_word(&chars, i));
    Some((if initials { INITIALS } else { found.score.min(LOOSE) }, found.hits))
}

fn subsequence(needle: &[char], name: &str) -> bool {
    let mut rest = name.chars().map(lower);
    needle.iter().all(|&q| rest.any(|c| c == q))
}

fn exe_matches(needle: &[char], exe: &Path, name: &str) -> bool {
    let Some(stem) = exe.file_stem().and_then(|s| s.to_str()) else { return false };
    let same = needle.len() == stem.chars().count() && stem.chars().map(lower).eq(needle.iter().copied());
    same && (subsequence(needle, name) || !HOSTS.iter().any(|h| stem.eq_ignore_ascii_case(h)))
}

/// Tier and marks for one app.
fn app_match(needle: &[char], app: &App) -> Option<(i32, Vec<usize>)> {
    let by_name = matched(needle, &app.name);
    if app.exe.as_deref().is_some_and(|exe| exe_matches(needle, exe, &app.name)) {
        let (score, hits) = by_name.unwrap_or_default();
        return Some((score.max(EXE), hits));
    }
    by_name
}

/// Every app the query matches, best first. Ties go to the shorter name.
pub fn rank(query: &str, apps: &[App], boost: &dyn Fn(&str) -> i32) -> Vec<Hit> {
    let needle = needle(query);
    let mut found: Vec<Hit> = apps
        .iter()
        .enumerate()
        .filter_map(|(index, app)| {
            let (score, hits) = app_match(&needle, app)?;
            Some(Hit { index, score: score + boost(&app.id), hits })
        })
        .collect();
    found.sort_by_cached_key(|h| {
        let name = &apps[h.index].name;
        (-h.score, name.chars().count(), name.to_lowercase())
    });
    found
}

#[cfg(test)]
#[path = "rank_tests.rs"]
mod tests;
