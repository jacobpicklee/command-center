//! Installed apps: the catalog, their icons, starting them, fuzzy matching and what gets used often.

mod catalog;
mod com;
mod filter;
mod fuzzy;
mod helper;
mod icon;
mod launch;
mod scan;
mod usage;
mod watch;
mod window;

use std::path::PathBuf;

pub use catalog::Catalog;
pub use fuzzy::{Match, fuzzy};
pub use helper::{ARGUMENT as SHELL, serve};
pub use icon::{icon, icon_for_file};
pub use launch::{ARGUMENT as OPEN, launch, open, open_from_arguments, open_with, show_in_folder};
pub use usage::Usage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct App {
    /// Stable across restarts: what `Usage`, pins and `by_id` refer to.
    pub id: String,
    pub name: String,
    pub exe: Option<PathBuf>,
    pub kind: AppKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppKind {
    /// `id` is the AppsFolder parsing name, usually the AUMID.
    Shell,
    /// `id` is the path of a Start menu `.lnk` that AppsFolder leaves out.
    Shortcut,
}
