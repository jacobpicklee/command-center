//! The line about addons at the bottom of the widget.

use super::addons::{Addons, Busy};
use crate::text::count;
use cc_play::wow::Wow;

/// What a click on its end does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Page,
    Check,
    Update,
    Cancel,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub bad: bool,
    pub end: Option<(Press, &'static str)>,
}

impl Line {
    /// `free` is how many can be updated now, without those of a game that runs.
    pub fn new(addons: &Addons, games: &[Wow], free: usize) -> Line {
        let line = |text: String, press, word| Line { text, bad: false, end: Some((press, word)) };
        if let Some((name, now, of)) = addons.now() {
            let stopping = matches!(addons.busy(), Some(Busy::Updating { stopping: true, .. }));
            let end = (!stopping).then_some((Press::Cancel, "Cancel"));
            return Line { text: format!("Updating {now} of {of}: {name}"), bad: false, end };
        }
        if addons.key() != Some(true) {
            return line("Addons".into(), Press::Page, "Set up");
        }
        let updates: usize = games.iter().map(|wow| addons.outdated(*wow).len()).sum();
        let busy = |text: &str| Line { text: text.into(), bad: false, end: None };
        match () {
            _ if addons.busy() == Some(&Busy::Checking) => busy("Checking addons"),
            _ if addons.busy().is_some() => busy("Addons"),
            _ if addons.trouble().is_some() => {
                Line { text: addons.trouble().unwrap_or_default().into(), bad: true, end: Some((Press::Page, "Show")) }
            }
            _ if free > 0 => line(count(free, "addon update"), Press::Update, "Update all"),
            _ if updates > 0 => busy("Close the game to update its addons"),
            _ if games.iter().any(|wow| !addons.is_checked(*wow)) => {
                line("Addons".into(), Press::Check, "Check for updates")
            }
            _ => line("Addons are up to date".into(), Press::Check, "Check again"),
        }
    }
}
