//! Hides the Windows taskbar, takes over the Win key, and puts both back whatever happens.
//!
//! Order matters in the app: `guard::run` for `--guard` first, then `install_crash_handlers`,
//! `Guard::spawn`, and only then `HiddenTaskbar::hide`. On the way out, drop the `Guard` last.

mod crash;
pub mod guard;
pub mod keys;
pub mod taskbar;
