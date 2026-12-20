//! Everything the overlay shows, as plain data, and the parts its pages share.

use super::nav::Tab;
use super::{modules, rail, settings};
use cc_core::theme::*;
use cc_core::{Canvas, Id, ModuleInfo, Page, PageIcon, Rect, Section, Style};

pub const QUIT: Id = Page::OVERLAY_IDS + 1;
pub const MODULES_TAB: Id = Page::OVERLAY_IDS + 2;
pub const SETTINGS_TAB: Id = Page::OVERLAY_IDS + 3;
pub const OVERLAY_KEY: Id = Page::OVERLAY_IDS + 4;
pub const LAUNCHER_KEY: Id = Page::OVERLAY_IDS + 5;
pub const AUTOSTART: Id = Page::OVERLAY_IDS + 6;
pub const HIDDEN: Id = Page::OVERLAY_IDS + 7;
pub const BACK: Id = Page::OVERLAY_IDS + 8;
/// Plus the place of the page in [`View::pages`].
pub const PAGE: Id = Page::OVERLAY_IDS + 0x100;
/// Plus the place of the module in [`View::modules`].
pub const MODULE: Id = Page::OVERLAY_IDS + 0x200;
/// Plus the place of the icon in [`View::hidden`].
pub const ICON: Id = Page::OVERLAY_IDS + 0x1000;

pub const ROW: f32 = 48.0;
pub const NAME: Style = Style::new(14.0, TEXT);
pub const SMALL: Style = Style::new(11.5, OVERLAY1);

/// What the Settings page is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sub {
    #[default]
    Main,
    /// Waiting for the user to press the new shortcut for this row.
    Recording(Id),
    /// The list of hidden tray icons.
    Hidden,
}

/// A module's page as the rail lists it.
pub struct Entry {
    pub section: Section,
    pub id: &'static str,
    pub title: String,
    pub icon: PageIcon,
    pub mark: Option<Color>,
}

pub struct View {
    pub tab: Tab,
    pub sub: Sub,
    /// Rows of hidden icons above the first one shown.
    pub scroll: usize,
    pub pages: Vec<Entry>,
    pub modules: Vec<ModuleInfo>,
    pub overlay_key: String,
    pub launcher_key: String,
    pub errors: Vec<String>,
    pub autostart: bool,
    pub hidden: Vec<String>,
    pub memory_mb: f32,
}

/// The frame and the overlay's own pages. A module's page is drawn on top by the module.
pub fn paint(v: &View, c: &Canvas) {
    c.panel();
    rail::paint(v, c);
    match v.tab {
        Tab::Modules => modules::paint(v, c, Page::AREA),
        Tab::Settings => settings::paint(v, c, Page::AREA),
        Tab::Page(_) => {}
    }
}

/// Title and one line about the page, at the top of `r`.
pub fn header(c: &Canvas, r: &mut Rect, title: &str, about: &str) {
    c.text(title, r.take_top(34.0), Style::new(19.0, TEXT).bold());
    c.text(about, r.take_top(22.0), Style::new(12.0, OVERLAY1));
    r.take_top(14.0);
}

/// A clickable full-width line. Returns the space for its content.
pub fn row(c: &Canvas, r: &mut Rect, id: Id, height: f32) -> Rect {
    let line = r.take_top(height);
    c.button(id, line);
    line.inset(14.0, 0.0)
}
