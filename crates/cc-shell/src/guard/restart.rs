//! Starting the app again after a crash, at most once in five minutes.

use super::{child, shutting_down};
use cc_base::log;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

const AT_MOST_EVERY_S: u64 = 300;

pub fn app() {
    if shutting_down() {
        return;
    }
    let path = cc_base::data_dir().join("guard.restart");
    let last = fs::read_to_string(&path).ok().and_then(|t| t.trim().parse().ok());
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if !allowed(last, now) {
        return log!("second failure within five minutes, staying off");
    }
    // Without the note there would be no limit, so no note means no restart.
    if let Err(e) = fs::write(&path, now.to_string()) {
        return log!("staying off, cannot write {}: {e}", path.display());
    }
    match child::start_app() {
        Ok(()) => log!("started the app again"),
        Err(e) => log!("could not start the app again: {e}"),
    }
}

/// A time in the near future counts as recent, one far off is a clock that was wrong.
fn allowed(last: Option<u64>, now: u64) -> bool {
    last.is_none_or(|last| last.abs_diff(now) >= AT_MOST_EVERY_S)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn once_per_five_minutes() {
        assert!(allowed(None, 1_000));
        assert!(!allowed(Some(1_000), 1_000));
        assert!(!allowed(Some(1_000), 1_299));
        assert!(allowed(Some(1_000), 1_300));
        assert!(!allowed(Some(1_010), 1_000), "clock set back a little");
        assert!(allowed(Some(9_000_000), 1_000), "clock was far off");
    }
}
