//! What monitors say they can do, kept in a file: asking takes about six seconds, in which the monitor hears nothing
//! else, and the answer is always the same.

use cc_base::{data_dir, log};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

/// Monitors remembered, the newest first.
const MOST: usize = 16;

/// One thread at a time reads and writes the file.
static FILE: Mutex<()> = Mutex::new(());

fn file() -> (MutexGuard<'static, ()>, PathBuf) {
    (FILE.lock().unwrap_or_else(|e| e.into_inner()), data_dir().join("monitors.txt"))
}

pub fn recall(id: &str) -> Option<String> {
    let (_only, path) = file();
    find(&std::fs::read_to_string(path).ok()?, id).map(String::from)
}

pub fn remember(id: &str, capabilities: &str) {
    let (_only, path) = file();
    let text = std::fs::read_to_string(&path).unwrap_or_default();
    if let Err(e) = std::fs::write(&path, add(&text, id, capabilities)) {
        log!("cannot remember what a monitor can do: {e}");
    }
}

/// Each line is an id, a tab and what the monitor said.
fn find<'a>(text: &'a str, id: &str) -> Option<&'a str> {
    text.lines().filter_map(|line| line.split_once('\t')).find(|(i, _)| *i == id).map(|(_, said)| said)
}

fn add(text: &str, id: &str, capabilities: &str) -> String {
    let said: String = capabilities.chars().filter(|c| !c.is_control()).collect();
    let others = text.lines().filter(|line| line.split_once('\t').is_some_and(|(i, _)| i != id));
    let mut all = format!("{id}\t{said}\n");
    others.take(MOST - 1).for_each(|line| all.extend([line, "\n"]));
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_each_monitor_once() {
        let text = add("", "a", "vcp(10\n12)");
        assert_eq!(find(&text, "a"), Some("vcp(1012)"), "always on one line");
        let text = add(&add(&text, "b", "vcp(12)"), "a", "vcp(14)");
        assert_eq!((find(&text, "a"), find(&text, "b")), (Some("vcp(14)"), Some("vcp(12)")));
        assert_eq!((text.lines().count(), find(&text, "c")), (2, None));
        assert_eq!(add("no tab in here\n", "a", "x"), "a\tx\n", "a broken line goes");
        let many = (0..40).fold(String::new(), |text, n| add(&text, &n.to_string(), "x"));
        assert_eq!((many.lines().count(), find(&many, "39"), find(&many, "0")), (MOST, Some("x"), None));
    }
}
