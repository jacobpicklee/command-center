//! Types and helpers shared by every crate. No UI.

mod image;
mod log;
mod picture;

use std::path::PathBuf;
use std::sync::{Arc, Once};
use windows::Win32::System::Com::CoIncrementMTAUsage;

pub use image::Image;
pub use log::write as log_write;

/// Called by a service when something changed. May run on any thread, so it only queues a message.
pub type Callback<T> = Arc<dyn Fn(T) + Send + Sync>;

/// UTF-16 with a terminating NUL, for `PCWSTR`.
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Text up to the first NUL in a fixed-size UTF-16 buffer.
pub fn from_wide(buf: &[u16]) -> String {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// `%LOCALAPPDATA%\command-center`, created if missing: log, usage counts, taskbar state.
pub fn data_dir() -> PathBuf {
    app_dir("LOCALAPPDATA")
}

/// `%APPDATA%\command-center`, created if missing: config.
pub fn config_dir() -> PathBuf {
    app_dir("APPDATA")
}

fn app_dir(var: &str) -> PathBuf {
    let base = std::env::var_os(var).map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("command-center");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Runs `f` and returns `default` if it panics. Wrap the body of every `extern "system"` callback:
/// a panic that crosses into Windows aborts the process.
pub fn no_panic<T>(default: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(default)
}

/// Keeps COM's multithreaded apartment alive for the life of the process. Call it before using COM on a thread that
/// ends. Otherwise the apartment goes with the last such thread, which leaves the WinRT factories that `windows` has
/// cached pointing at nothing, and loses a handle each time.
pub fn keep_mta() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        if let Err(e) = unsafe { CoIncrementMTAUsage() } {
            log!("CoIncrementMTAUsage failed: {e}");
        }
    });
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log_write(module_path!(), &format!($($arg)*)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_round_trip() {
        let w = wide("Ünï ✓");
        assert_eq!(w.last(), Some(&0));
        assert_eq!(from_wide(&w), "Ünï ✓");
        assert_eq!(from_wide(&[65, 66]), "AB");
    }

    #[test]
    fn no_panic_returns_default() {
        assert_eq!(no_panic(7, || panic!("expected in test")), 7);
        assert_eq!(no_panic(7, || 1), 1);
    }
}
