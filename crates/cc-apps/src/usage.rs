//! What gets opened often. One `score<TAB>time<TAB>id` line per app, fading with age.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const HALF_LIFE_SECS: f64 = 14.0 * 24.0 * 3600.0;
const MAX_ENTRIES: usize = 500;

#[derive(Clone, Copy, Default)]
struct Entry {
    score: f64,
    at: u64,
}

impl Entry {
    fn score_at(&self, now: u64) -> f64 {
        self.score * 0.5f64.powf(now.saturating_sub(self.at) as f64 / HALF_LIFE_SECS)
    }
}

pub struct Usage {
    path: PathBuf,
    entries: HashMap<String, Entry>,
}

impl Usage {
    /// Reads `data_dir()\usage.txt`; a missing or damaged file just means less history.
    pub fn load() -> Usage {
        Usage::at(cc_base::data_dir().join("usage.txt"))
    }

    fn at(path: PathBuf) -> Usage {
        let entries = read(&path).unwrap_or_default();
        Usage { path, entries }
    }

    /// Counts one use of `id` and saves.
    pub fn record(&mut self, id: &str) {
        self.record_at(id, now());
    }

    /// Added to a match score, so what you open often wins close calls. 0 to 60.
    pub fn boost(&self, id: &str) -> i32 {
        self.boost_at(id, now())
    }

    /// The `n` most used ids, best first.
    pub fn top(&self, n: usize) -> Vec<String> {
        self.top_at(n, now())
    }

    fn record_at(&mut self, id: &str, now: u64) {
        if id.is_empty() || id.contains(['\n', '\r']) {
            return;
        }
        // Another `Usage` may have saved since this one was loaded.
        let may_save = match read(&self.path) {
            Ok(entries) => {
                self.entries = entries;
                true
            }
            Err(e) => e.kind() == ErrorKind::NotFound,
        };
        let entry = self.entries.entry(id.to_owned()).or_default();
        *entry = Entry { score: entry.score_at(now) + 1.0, at: now };
        while self.entries.len() > MAX_ENTRIES {
            let weakest = self.entries.iter().min_by(|a, b| a.1.score_at(now).total_cmp(&b.1.score_at(now)));
            let Some(weakest) = weakest.map(|(id, _)| id.clone()) else { break };
            self.entries.remove(&weakest);
        }
        if may_save && let Err(e) = self.save() {
            cc_base::log!("saving usage: {e}");
        }
    }

    fn boost_at(&self, id: &str, now: u64) -> i32 {
        let score = self.entries.get(id).map_or(0.0, |e| e.score_at(now));
        ((1.0 + score).log2() * 12.0).round().min(60.0) as i32
    }

    fn top_at(&self, n: usize, now: u64) -> Vec<String> {
        let mut all: Vec<_> = self.entries.iter().map(|(id, e)| (e.score_at(now), e.at, id)).collect();
        all.sort_by(|a, b| b.0.total_cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
        all.into_iter().take(n).map(|(_, _, id)| id.clone()).collect()
    }

    /// Writes beside the file and renames over it, so a crash leaves the old one whole.
    fn save(&self) -> std::io::Result<()> {
        let text: String = self.entries.iter().map(|(id, e)| format!("{:.6}\t{}\t{id}\n", e.score, e.at)).collect();
        let temp = self.path.with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&temp, text)?;
        std::fs::rename(&temp, &self.path).inspect_err(|_| {
            let _ = std::fs::remove_file(&temp);
        })
    }
}

fn read(path: &Path) -> std::io::Result<HashMap<String, Entry>> {
    let bytes = std::fs::read(path)?;
    Ok(String::from_utf8_lossy(&bytes).lines().filter_map(parse).collect())
}

fn parse(line: &str) -> Option<(String, Entry)> {
    let mut parts = line.splitn(3, '\t');
    let score: f64 = parts.next()?.parse().ok()?;
    let at = parts.next()?.parse().ok()?;
    let id = parts.next()?;
    (score.is_finite() && score >= 0.0 && !id.is_empty()).then(|| (id.to_owned(), Entry { score, at }))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: u64 = 24 * 3600;
    const T0: u64 = 1_800_000_000;

    fn temp(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("cc-apps-{name}-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn survives_a_reload() {
        let path = temp("reload");
        let mut usage = Usage::at(path.clone());
        usage.record_at(r"C:\Games\a game.exe", T0);
        usage.record_at("MSEdge", T0);
        usage.record_at("MSEdge", T0);
        let loaded = Usage::at(path.clone());
        assert_eq!(loaded.top_at(5, T0), ["MSEdge", r"C:\Games\a game.exe"]);
        assert_eq!(loaded.boost_at("MSEdge", T0), usage.boost_at("MSEdge", T0));
        assert_eq!(loaded.boost_at("never", T0), 0);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn old_use_fades() {
        let path = temp("fade");
        let mut usage = Usage::at(path.clone());
        for _ in 0..3 {
            usage.record_at("old", T0);
        }
        for _ in 0..2 {
            usage.record_at("new", T0 + 28 * DAY);
        }
        // Three uses four weeks ago are worth 0.75 of one today.
        assert_eq!(usage.top_at(2, T0 + 28 * DAY), ["new", "old"]);
        let now = usage.entries["old"].score_at(T0 + 14 * DAY);
        assert!((now - 1.5).abs() < 1e-3, "{now}");
        assert!(usage.boost_at("old", T0) > usage.boost_at("old", T0 + 28 * DAY));
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn two_holders_do_not_overwrite_each_other() {
        let path = temp("two");
        let (mut a, mut b) = (Usage::at(path.clone()), Usage::at(path.clone()));
        a.record_at("one", T0);
        b.record_at("two", T0);
        let mut both = Usage::at(path.clone()).top_at(5, T0);
        both.sort();
        assert_eq!(both, ["one", "two"]);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn stays_bounded_and_skips_bad_lines() {
        let path = temp("bounded");
        std::fs::write(&path, "rubbish\nnan\t1\tx\n2.0\t1800000000\tkept\n\n").unwrap();
        let mut usage = Usage::at(path.clone());
        assert_eq!(usage.top_at(5, T0), ["kept"]);
        usage.record_at("two\nlines", T0);
        for i in 0..MAX_ENTRIES + 20 {
            usage.record_at(&format!("app{i}"), T0);
        }
        assert_eq!(usage.entries.len(), MAX_ENTRIES);
        assert!(usage.entries.contains_key("kept"), "the strongest entry is not the one dropped");
        std::fs::remove_file(path).unwrap();
    }
}
