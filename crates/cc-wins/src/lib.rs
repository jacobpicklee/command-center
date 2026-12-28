//! Which windows belong on a taskbar, which one is active, and how to switch between them.

mod actions;
mod filter;
mod icon;
mod process;
mod tracker;
mod window;

use std::path::PathBuf;

pub use actions::{activate, close, minimize};
pub use icon::{exe_icon, icon};
pub use process::{is_hung, is_minimized, main_window, main_windows};
pub use tracker::Tracker;

/// One window that belongs on a taskbar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    /// The app's exe. For a Store app this is the app's own process, not ApplicationFrameHost.exe;
    /// it is empty in the rare moment before that process can be found.
    pub exe: PathBuf,
    /// The AUMID set on the window, else the one of its packaged process.
    pub aumid: Option<String>,
    /// `HMONITOR`. A minimized window keeps the monitor it was on.
    pub monitor: isize,
    pub minimized: bool,
    pub flashing: bool,
}
