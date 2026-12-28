//! What one query shows: the rows, in order. Pure.

use crate::files::FileHit;
use crate::rank::{self, needle};
use crate::{calc, web};
use cc_apps::App;
use cc_sys::processes::Proc;

/// The most rows a query can have.
pub const MOST: usize = 20;
/// Rows on an empty query.
const HABITS: usize = 6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sys {
    Lock,
    Sleep,
    Restart,
    ShutDown,
    SignOut,
    EmptyBin,
}

/// Title first, then other words that find it.
const SYSTEM: [(Sys, &[&str]); 6] = [
    (Sys::Lock, &["Lock"]),
    (Sys::Sleep, &["Sleep", "suspend"]),
    (Sys::Restart, &["Restart", "reboot"]),
    (Sys::ShutDown, &["Shut down", "shutdown", "power off"]),
    (Sys::SignOut, &["Sign out", "signout", "log out", "logout", "log off", "logoff"]),
    (Sys::EmptyBin, &["Empty recycle bin", "trash"]),
];

impl Sys {
    pub fn title(self) -> &'static str {
        SYSTEM.iter().find(|(s, _)| *s == self).map_or("", |(_, words)| words[0])
    }
    /// These close programs, so Enter is asked for twice.
    pub fn asks_first(self) -> bool {
        matches!(self, Sys::Restart | Sys::ShutDown | Sys::SignOut)
    }
}

/// What Enter does to a row. Also how a row is recognised when the list is rebuilt.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    App(App),
    System(Sys),
    Calc(String),
    File(FileHit),
    Command(String),
    Process(Proc),
    Url(String),
    Search(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub target: Target,
    pub title: String,
    /// Characters of the title to mark.
    pub hits: Vec<usize>,
    pub subtitle: String,
}

impl Item {
    fn new(target: Target, title: impl Into<String>, subtitle: impl Into<String>) -> Item {
        Item { target, title: title.into(), hits: Vec::new(), subtitle: subtitle.into() }
    }
}

#[derive(Debug, PartialEq)]
pub enum Mode<'a> {
    Empty,
    /// After `>`.
    Command(&'a str),
    /// After `kill`.
    Kill(&'a str),
    Search(&'a str),
}

impl<'a> Mode<'a> {
    pub fn of(query: &'a str) -> Mode<'a> {
        let text = query.trim_start();
        if let Some(command) = text.strip_prefix('>') {
            return Mode::Command(command.trim());
        }
        let text = text.trim_end();
        match text.split_at_checked(4) {
            Some((word, rest)) if word.eq_ignore_ascii_case("kill") && (rest.is_empty() || rest.starts_with(' ')) => {
                Mode::Kill(rest.trim())
            }
            _ if text.is_empty() => Mode::Empty,
            _ => Mode::Search(text),
        }
    }
}

pub struct Sources<'a> {
    pub apps: &'a [App],
    /// False until the catalog's first load.
    pub loaded: bool,
    pub boost: &'a dyn Fn(&str) -> i32,
    /// Most used app ids.
    pub top: &'a [String],
    /// File results to show for this query.
    pub files: &'a [FileHit],
    /// A file answer is coming and there is nothing to show for it yet.
    pub waiting: bool,
    pub processes: Option<&'a [Proc]>,
    /// The system command waiting for its second Enter.
    pub confirm: Option<Sys>,
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    pub items: Vec<Item>,
    /// False: do not highlight a row yet, so that one arriving late may still take the top.
    pub settled: bool,
    pub status: Option<&'static str>,
}

fn answered(items: Vec<Item>) -> Answer {
    Answer { items, settled: true, status: None }
}

pub fn answer(query: &str, s: &Sources) -> Answer {
    match Mode::of(query) {
        Mode::Empty => answered(habits(s)),
        Mode::Command(command) => answered(vec![command_item(command)]),
        Mode::Kill(name) => kill(name, s.processes),
        Mode::Search(text) => search(text, s),
    }
}

fn app_item(app: &App, hits: Vec<usize>) -> Item {
    Item { target: Target::App(app.clone()), title: app.name.clone(), hits, subtitle: "App".into() }
}

fn habits(s: &Sources) -> Vec<Item> {
    let by_id = |id: &String| s.apps.iter().find(|a| &a.id == id);
    s.top.iter().filter_map(by_id).take(HABITS).map(|a| app_item(a, Vec::new())).collect()
}

fn command_item(command: &str) -> Item {
    let title = if command.is_empty() { "Open a command window" } else { command };
    Item::new(Target::Command(command.into()), title, "Run in a command window")
}

fn kill(name: &str, processes: Option<&[Proc]>) -> Answer {
    let Some(processes) = processes else {
        return Answer { items: Vec::new(), settled: true, status: Some("Reading processes…") };
    };
    let needle = needle(name);
    let mut found: Vec<(&Proc, Vec<usize>)> = processes
        .iter()
        .filter_map(|p| {
            let marks = if needle.is_empty() { Vec::new() } else { rank::matched(&needle, &p.name)?.1 };
            Some((p, marks))
        })
        .collect();
    found.sort_by_key(|(p, _)| std::cmp::Reverse(p.memory));
    let items: Vec<Item> = found
        .into_iter()
        .take(MOST)
        .map(|(p, hits)| {
            let subtitle = format!("PID {} · {}", p.pid, megabytes(p.memory));
            Item { target: Target::Process(p.clone()), title: p.name.clone(), hits, subtitle }
        })
        .collect();
    let status = items.is_empty().then_some("No matching process");
    Answer { items, settled: true, status }
}

fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1024.0 {
        format!("{:.1} GB", mb / 1024.0)
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

/// System commands matching at the start of a word, from three letters on. Each scores just under
/// an app that matches as well.
fn system_items(needle: &[char], confirm: Option<Sys>) -> Vec<(i32, Item)> {
    if needle.len() < 3 {
        return Vec::new();
    }
    SYSTEM
        .iter()
        .filter_map(|&(sys, words)| {
            let best = words
                .iter()
                .enumerate()
                .filter_map(|(i, word)| Some((rank::matched(needle, word)?, i == 0)))
                .max_by_key(|((score, _), title)| (*score, *title))?;
            let ((score, hits), is_title) = best;
            (score >= rank::WORD).then(|| {
                let title = sys.title();
                let mut item = Item::new(Target::System(sys), title, "System");
                item.hits = if is_title { hits } else { Vec::new() };
                if confirm == Some(sys) {
                    item.title = format!("{title}?");
                    item.hits.clear();
                    item.subtitle = "Press Enter again".into();
                }
                (score - 5, item)
            })
        })
        .collect()
}

fn search(text: &str, s: &Sources) -> Answer {
    let needle = needle(text);
    let mut items = Vec::new();
    if let Some(result) = calc::evaluate(text) {
        let subtitle = format!("{text} · Enter copies");
        items.push(Item::new(Target::Calc(result.clone()), result, subtitle));
    }
    if !s.loaded {
        return Answer { items, settled: true, status: Some("Loading apps…") };
    }

    let mut scored: Vec<(i32, Item)> = rank::rank(text, s.apps, s.boost)
        .into_iter()
        .take(MOST)
        .map(|h| (h.score, app_item(&s.apps[h.index], h.hits)))
        .collect();
    scored.extend(system_items(&needle, s.confirm));
    // Stable, so equals keep the order they came in.
    scored.sort_by_key(|(score, _)| std::cmp::Reverse(*score));
    items.extend(scored.into_iter().map(|(_, item)| item));
    items.truncate(MOST - 1);

    let local = items.len();
    items.extend(s.files.iter().take(MOST - 1 - local).map(file_item));
    let address = web::address(text);
    // Nothing but a web search to offer, and a file may still take its place.
    let settled = !(s.waiting && local == 0 && address.is_none());
    items.push(match address {
        Some(url) => Item::new(Target::Url(url.clone()), format!("Open {text}"), url),
        None => Item::new(Target::Search(web::google(text)), format!("Search Google for “{text}”"), "google.com"),
    });
    // An address is what was meant, so it goes above the files when nothing else matched.
    if local == 0
        && matches!(items.last(), Some(Item { target: Target::Url(_), .. }))
        && let Some(url) = items.pop()
    {
        items.insert(0, url);
    }
    Answer { items, settled, status: None }
}

fn file_item(file: &FileHit) -> Item {
    Item::new(Target::File(file.clone()), file.name(), short_path(file.folder_path(), 62))
}

/// Keeps the drive and the last folders, which say the most.
fn short_path(path: &str, most: usize) -> String {
    let count = path.chars().count();
    if count <= most {
        return path.into();
    }
    let head: String = path.chars().take(3).collect();
    let tail: String = path.chars().skip(count - (most - 4)).collect();
    let tail = tail.find('\\').map_or(tail.as_str(), |i| &tail[i..]);
    format!("{head}…{tail}")
}

#[cfg(test)]
#[path = "answer_tests.rs"]
mod tests;
