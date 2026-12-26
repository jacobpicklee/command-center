//! What the page says about the state a game is in.

use crate::flow::{Doing, Flow, Trouble, Work};
use cc_play::{Progress, Status};
use std::time::{Duration, Instant};

/// How a game calls things.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Words {
    pub game: &'static str,
    /// One character, such as "toon".
    pub character: &'static str,
    /// How many of them an account has at most.
    pub most: u8,
}

/// What a button on the card does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Cancel,
    Update,
    TryAgain,
    Check,
    Dismiss,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardButton {
    pub press: Press,
    pub glyph: char,
    pub word: &'static str,
    /// False while it cannot be pressed.
    pub on: bool,
}

/// The box above the lists: something goes on, or something needs the user.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub title: String,
    pub detail: String,
    /// At the right end of the detail line.
    pub side: String,
    pub bar: Option<f32>,
    pub button: Option<CardButton>,
    pub bad: bool,
}

pub fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

enum State {
    /// A new version, not here yet.
    Out,
    Is(&'static str),
    Unknown,
}

/// `v1.12.3, up to date    12 toons online`
pub fn status(flow: &Flow, words: Words) -> String {
    let answer = flow.status().and_then(|s| s.as_ref().ok());
    let version = answer.map_or("", |s| s.version.as_str());
    let state = if flow.installed() == Some(false) {
        State::Is("not installed")
    } else if flow.is_updating() {
        State::Out
    } else if let Work::Checking { .. } = flow.work() {
        State::Is("checking files")
    } else {
        match flow.found().map(|f| f.check.outdated.is_empty()) {
            Some(true) => State::Is("up to date"),
            Some(false) => State::Out,
            None => State::Unknown,
        }
    };
    let first = match (state, version) {
        (State::Out, "") => "An update is out".into(),
        (State::Out, v) => format!("{v} is out"),
        (State::Is(what), "") => first_upper(what),
        (State::Is(what), v) => format!("{v}, {what}"),
        (State::Unknown, "") if matches!(flow.status(), Some(Err(_))) => "No answer from the server".into(),
        (State::Unknown, v) => v.into(),
    };
    let second = match (flow.playing(), answer.and_then(|s| s.players)) {
        (0, Some(n)) => format!("{} online", count(n as usize, words.character)),
        (0, None) => String::new(),
        (n, _) => format!("{n} of your {}s playing", words.character),
    };
    [first, second].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("    ")
}

fn first_upper(s: &str) -> String {
    let mut chars = s.chars();
    chars.next().map_or(String::new(), |c| c.to_uppercase().chain(chars).collect())
}

/// Why nobody can play right now, and something the user should know.
pub fn news(flow: &Flow) -> (Option<String>, Option<String>) {
    let Some(Ok(Status { closed, notice, .. })) = flow.status() else { return (None, None) };
    (closed.as_ref().map(|why| format!("Closed: {why}")), notice.clone())
}

pub fn card(flow: &Flow) -> Option<Card> {
    if flow.is_updating() {
        return update_card(flow);
    }
    if let Some((name, why)) = flow.failed().last() {
        return Some(failed_card(name, why, flow));
    }
    if let Some(trouble) = flow.trouble() {
        return Some(trouble_card(trouble, flow));
    }
    let check = &flow.found()?.check;
    if check.outdated.is_empty() {
        return None;
    }
    let button = |word| Some(CardButton { press: Press::Update, glyph: '\u{f019}', word, on: flow.can_update() });
    let bytes = size(check.bytes);
    if flow.installed() == Some(false) {
        let (title, detail) = ("Not installed yet".into(), format!("{bytes} to download"));
        return Some(Card { title, detail, button: button("Install"), ..Card::default() });
    }
    let close = if flow.playing() > 0 { ". Close the game to install it" } else { "" };
    let detail = format!("{}, {bytes}{close}", count(check.outdated.len(), "file"));
    Some(Card { title: "An update is ready".into(), detail, button: button("Update"), ..Card::default() })
}

fn update_card(flow: &Flow) -> Option<Card> {
    let Work::Updating { step, rate, stopping, .. } = flow.work() else { return None };
    let verb = if flow.installed() == Some(false) { "Installing" } else { "Updating" };
    let mut card = Card { title: verb.into(), bar: Some(0.0), ..Card::default() };
    let share = |done: u64, of: u64| Some(if of == 0 { 0.0 } else { (done as f64 / of as f64) as f32 });
    match *step {
        None => {}
        Some(Progress::Checking { done, of }) => {
            card.title = "Looking at what is already here".into();
            card.detail = format!("{done} of {}", count(of, "file"));
            card.bar = share(done as u64, of as u64);
        }
        Some(Progress::Downloading { done, of, bytes, of_bytes }) => {
            card.title = format!("{verb}, file {} of {of}", (done + 1).min(of));
            card.detail = part(bytes, of_bytes);
            let left = rate.remaining(of_bytes).map(|t| format!(", {} left", time(t))).unwrap_or_default();
            card.side = rate.speed().map(|s| format!("{}/s{left}", size(s))).unwrap_or_default();
            card.bar = share(bytes, of_bytes);
        }
        Some(Progress::Installing) => {
            card.title = "Moving the new files into place".into();
            card.bar = Some(1.0);
        }
    }
    if *stopping {
        (card.title, card.side) = ("Stopping".into(), String::new());
    } else if *step != Some(Progress::Installing) {
        card.button = Some(CardButton { press: Press::Cancel, glyph: ' ', word: "Cancel", on: true });
    }
    Some(card)
}

fn failed_card(name: &str, why: &str, flow: &Flow) -> Card {
    let title = match flow.failed().len() {
        0 | 1 => format!("{name} did not start"),
        n => format!("{name} and {} more did not start", n - 1),
    };
    let detail = match flow.unchecked() {
        None => why.into(),
        Some(u) => format!("{}. The files could not be checked either: {u}", why.trim_end_matches('.')),
    };
    let button = Some(CardButton { press: Press::Dismiss, glyph: '\u{f00c}', word: "OK", on: true });
    Card { title, detail, button, bad: true, ..Card::default() }
}

fn trouble_card(trouble: &Trouble, flow: &Flow) -> Card {
    let idle = matches!(flow.work(), Work::Nothing);
    let again = |press, word, on| Some(CardButton { press, glyph: '\u{f021}', word, on });
    let (title, why, button) = match trouble {
        Trouble::Check(why) => {
            ("The files could not be checked", why.as_str(), again(Press::Check, "Check again", idle))
        }
        Trouble::Update(why) => {
            ("The update did not finish", why.as_str(), again(Press::TryAgain, "Try again", flow.can_update()))
        }
        Trouble::SignedOut => (
            "Sign in again",
            "The server knows none of these accounts any more. Without one, files cannot be checked.",
            None,
        ),
    };
    Card { title: title.into(), detail: why.into(), button, bad: true, ..Card::default() }
}

/// The line at the bottom, and whether "Check again" belongs beside it.
pub fn foot(flow: &Flow, now: Instant) -> (String, bool) {
    match flow.work() {
        Work::Checking { files: (_, 0), .. } => ("Checking files".into(), false),
        Work::Checking { files: (done, of), .. } => (format!("Checking files, {done} of {of}"), false),
        Work::Updating { .. } => ("The game folder changes once every file is here and checked".into(), false),
        Work::Nothing => {
            let text = flow.found().map(|f| {
                let ago = age(now.saturating_duration_since(f.at));
                format!("{} checked {ago}", count(f.check.files, "file"))
            });
            (text.unwrap_or_default(), true)
        }
    }
}

/// What stands beside an account's name.
pub fn account(doing: Doing, slot: Option<u8>, words: Words) -> String {
    match (doing, slot) {
        (Doing::Playing, _) => "playing".into(),
        (Doing::Starting, _) => "starting".into(),
        (Doing::Waiting, _) => "waiting".into(),
        (Doing::SignedOut, _) => "signed out".into(),
        (Doing::Nothing, Some(slot)) => format!("{} {}", words.character, u32::from(slot) + 1),
        (Doing::Nothing, None) => "pick in game".into(),
    }
}

pub fn group(accounts: usize, playing: usize, words: Words) -> String {
    let all = count(accounts, words.character);
    match accounts {
        0 => "No accounts yet".into(),
        _ if playing > 0 => format!("{playing} of {all} playing"),
        1 => all,
        2 | 3 => format!("{all}, each in a corner of the screen"),
        4 => format!("{all}, one in each corner of the screen"),
        _ => format!("{all}, the first four in the corners of the screen"),
    }
}

/// What the widget says about an account.
pub fn character(slot: Option<u8>, words: Words) -> String {
    first_upper(&account(Doing::Nothing, slot, words))
}

/// What the widget says about a group.
pub fn group_in_short(accounts: usize, playing: usize, words: Words) -> String {
    let all = count(accounts, words.character);
    match accounts {
        0 => "No accounts yet".into(),
        _ if playing > 0 => format!("{playing} of {all} playing"),
        _ => all,
    }
}

/// After this long, the widget no longer says that the game is up to date.
pub const KNOWN_FOR: Duration = Duration::from_secs(3600);
pub const CHECK: &str = "Check now";

/// The state in a word or two for the widget, and whether a click on it checks the files.
pub fn brief(flow: &Flow, now: Instant) -> (String, bool) {
    match flow.work() {
        Work::Updating { .. } => (String::new(), false),
        Work::Checking { files: (_, 0), .. } => ("Checking files".into(), false),
        Work::Checking { files: (done, of), .. } => (format!("Checking, {}%", done * 100 / of), false),
        // The card says what is the matter, and has the button for it.
        Work::Nothing if card(flow).is_some() || flow.accounts().is_empty() => (String::new(), false),
        Work::Nothing => {
            let known = flow.found().is_some_and(|f| now.saturating_duration_since(f.at) < KNOWN_FOR);
            (if known { "Up to date" } else { CHECK }.into(), true)
        }
    }
}

const KB: u64 = 1 << 10;
const MB: u64 = 1 << 20;
const GB: f64 = (1u64 << 30) as f64;

pub fn size(bytes: u64) -> String {
    match bytes {
        b if b < MB => format!("{} KB", b.div_ceil(KB)),
        b if b < 1000 * MB => format!("{} MB", (b + MB / 2) / MB),
        b => format!("{:.1} GB", b as f64 / GB),
    }
}

/// `212 of 486 MB`, both in the unit of the second.
fn part(done: u64, of: u64) -> String {
    let done = match of {
        _ if of < MB => done.div_ceil(KB).to_string(),
        _ if of < 1000 * MB => ((done + MB / 2) / MB).to_string(),
        _ => format!("{:.1}", done as f64 / GB),
    };
    format!("{done} of {}", size(of))
}

fn time(t: Duration) -> String {
    match t.as_secs() {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{} min", s.div_ceil(60)),
        s => format!("{} h {} min", s / 3600, s % 3600 / 60),
    }
}

fn age(t: Duration) -> String {
    match t.as_secs() / 60 {
        0 => "just now".into(),
        1 => "a minute ago".into(),
        m if m < 60 => format!("{m} minutes ago"),
        m if m < 120 => "an hour ago".into(),
        m if m < 1440 => format!("{} hours ago", m / 60),
        _ => "more than a day ago".into(),
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod tests;
