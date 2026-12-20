//! The state file: what the taskbar setting was before we touched it, and which process did.
//! It exists exactly as long as the taskbar is ours, so a missing file means "leave it alone".

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Saved {
    /// The `ABM_GETSTATE` value to go back to.
    pub state: u32,
    /// The process that hides the taskbar, or `NOBODY` once someone began to restore it.
    pub pid: u32,
}

pub const NOBODY: u32 = 0;

pub fn path() -> PathBuf {
    cc_base::data_dir().join("taskbar.state")
}

/// `None` only if there is no file. Damaged contents give state 0, the stock setting.
pub fn read(path: &Path) -> Option<Saved> {
    match fs::read_to_string(path) {
        Ok(text) => Some(parse(&text)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => Some(Saved { state: 0, pid: NOBODY }),
    }
}

fn parse(text: &str) -> Saved {
    let mut parts = text.split_whitespace().map(|p| p.parse().ok());
    let mut next = || parts.next().flatten().unwrap_or(0);
    // Only ABS_AUTOHIDE (1) and ABS_ALWAYSONTOP (2) exist.
    Saved { state: next() & 3, pid: next() }
}

/// Replaces the file in one step, so a crash or power cut never leaves half of it.
pub fn write(path: &Path, saved: Saved) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    write!(file, "{} {}", saved.state, saved.pid)?;
    file.sync_all()?;
    drop(file);
    fs::rename(new, path)
}

pub fn delete(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_damage() {
        let path = std::env::temp_dir().join(format!("cc-shell-test-{}.state", std::process::id()));
        assert_eq!(read(&path), None);
        for saved in [Saved { state: 0, pid: 7 }, Saved { state: 3, pid: u32::MAX }] {
            write(&path, saved).unwrap();
            assert_eq!(read(&path), Some(saved));
        }
        for (text, state, pid) in [("", 0, 0), ("\0\0\0", 0, 0), ("2", 2, 0), ("x 9", 0, 9), ("255 9 junk", 3, 9)] {
            fs::write(&path, text).unwrap();
            assert_eq!(read(&path), Some(Saved { state, pid }), "{text:?}");
        }
        fs::write(&path, [0xff, 0xfe, 0x80]).unwrap();
        assert_eq!(read(&path), Some(Saved { state: 0, pid: 0 }), "not UTF-8");
        delete(&path).unwrap();
        delete(&path).unwrap();
        assert_eq!(read(&path), None);
    }
}
