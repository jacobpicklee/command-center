use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::Mutex;

const MAX_BYTES: u64 = 1024 * 1024;
static LOCK: Mutex<()> = Mutex::new(());

/// Appends one line to `log.txt`. The file starts over once it passes 1 MB, keeping one old copy.
pub fn write(module: &str, text: &str) {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let path = crate::data_dir().join("log.txt");
    if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_BYTES) {
        let _ = fs::rename(&path, path.with_extension("old.txt"));
    }
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{secs} {module}: {text}");
    }
    #[cfg(debug_assertions)]
    eprintln!("{module}: {text}");
}
