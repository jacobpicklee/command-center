//! What stays on the disk: `emerald.sav`, as the cartridge would keep it, and `emerald.state`, the whole machine when it
//! was last stopped. The state only counts together with the emulator, the game and the save it was made with.

use crate::{FIRST_SAVE, GAME, LIBRARY};
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hasher};
use std::io::{self, Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SAVE: &str = "emerald.sav";
const STATE: &str = "emerald.state";
/// A helper that was just told to end may still be writing.
const PATIENCE: Duration = Duration::from_secs(10);
/// What the cartridge keeps. Other programs put the time behind it.
const SAVE_SIZES: std::ops::RangeInclusive<usize> = 0x2_0000..=0x2_0000 + 16;
/// The hashes of game and emulator, and of the save, come first.
const HEAD: usize = 16;

pub struct Saves {
    folder: PathBuf,
    game: u64,
    /// What is in the file.
    saved: Vec<u8>,
    /// Nobody else plays in this folder while it is open.
    _lock: File,
}

impl Saves {
    /// `files` has the game and the emulator, and maybe a save to begin with.
    pub fn open(folder: &Path, files: &Path) -> Result<Saves, String> {
        fs::create_dir_all(folder).map_err(|e| format!("no folder for the save: {e}"))?;
        let lock = lock(&folder.join("lock"), PATIENCE).map_err(|e| format!("the game is running already: {e}"))?;
        let mut hasher = DefaultHasher::new();
        for name in [GAME, LIBRARY] {
            hash_file(&files.join(name), &mut hasher).map_err(|e| format!("{name} cannot be read: {e}"))?;
        }
        let game = hasher.finish();
        let own = folder.join(SAVE);
        let saved = match fs::read(&own) {
            Ok(save) => save,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let first = fs::read(files.join(FIRST_SAVE)).unwrap_or_default();
                if first.is_empty() {
                    return Ok(Saves { folder: folder.into(), game, saved: first, _lock: lock });
                }
                first
            }
            Err(e) => return Err(format!("the save cannot be read: {e}")),
        };
        // Better no game than one that writes over something we do not know.
        if !SAVE_SIZES.contains(&saved.len()) {
            return Err(format!("{} is not a save of this game", own.display()));
        }
        Ok(Saves { folder: folder.into(), game, saved, _lock: lock })
    }

    /// Empty for a new game.
    pub fn saved(&self) -> &[u8] {
        &self.saved
    }

    /// The machine as it was stopped, if emulator, game and save are still the same. It is gone after that: if it brings the
    /// emulator down, the next start is from the save.
    pub fn take_state(&self) -> Option<Vec<u8>> {
        let path = self.folder.join(STATE);
        let mut state = fs::read(&path).ok()?;
        fs::remove_file(&path).ok()?;
        (state.get(..HEAD)? == self.head()).then(|| state.split_off(HEAD))
    }

    /// Does nothing if it is in the file already.
    pub fn save(&mut self, save: Vec<u8>) -> io::Result<()> {
        if save != self.saved && !save.is_empty() {
            replace(&self.folder.join(SAVE), &[&save])?;
            self.saved = save;
        }
        Ok(())
    }

    /// After [`Saves::save`].
    pub fn keep_state(&self, state: &[u8]) -> io::Result<()> {
        replace(&self.folder.join(STATE), &[&self.head(), state])
    }

    fn head(&self) -> [u8; HEAD] {
        let mut hasher = DefaultHasher::new();
        hasher.write(&self.saved);
        let mut head = [0; HEAD];
        head[..8].copy_from_slice(&self.game.to_le_bytes());
        head[8..].copy_from_slice(&hasher.finish().to_le_bytes());
        head
    }
}

/// Windows lets go of it when the process ends, however that happens.
fn lock(path: &Path, patience: Duration) -> io::Result<File> {
    let until = Instant::now() + patience;
    loop {
        match OpenOptions::new().write(true).create(true).truncate(false).share_mode(0).open(path) {
            Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            done => return done,
        }
    }
}

/// In pieces, as the game is 16 MB.
fn hash_file(path: &Path, hasher: &mut DefaultHasher) -> io::Result<()> {
    let mut file = File::open(path)?;
    let mut piece = vec![0; 64 * 1024];
    loop {
        match file.read(&mut piece)? {
            0 => return Ok(()),
            n => hasher.write(&piece[..n]),
        }
    }
}

/// Either the old file or the whole new one is there, whatever happens.
fn replace(path: &Path, parts: &[&[u8]]) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut file = File::create(&new)?;
    for part in parts {
        file.write_all(part)?;
    }
    file.sync_all()?;
    drop(file);
    fs::rename(&new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folders(PathBuf);

    impl Folders {
        fn new(name: &str) -> Folders {
            let root = std::env::temp_dir().join(format!("cc-emerald-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            fs::create_dir_all(root.join("files")).unwrap();
            fs::write(root.join("files").join(GAME), b"a game").unwrap();
            fs::write(root.join("files").join(LIBRARY), b"an emulator").unwrap();
            Folders(root)
        }
        fn files(&self) -> PathBuf {
            self.0.join("files")
        }
        fn own(&self) -> PathBuf {
            self.0.join("own")
        }
        fn open(&self) -> Result<Saves, String> {
            Saves::open(&self.own(), &self.files())
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn save(with: u8) -> Vec<u8> {
        vec![with; 0x2_0000]
    }

    #[test]
    fn the_own_save_wins() {
        let folders = Folders::new("own");
        assert!(folders.open().unwrap().saved().is_empty(), "a new game");
        fs::write(folders.files().join(FIRST_SAVE), save(1)).unwrap();
        let mut saves = folders.open().unwrap();
        assert_eq!(saves.saved(), save(1));
        assert!(!folders.own().join(SAVE).exists(), "written only when the game saves");
        saves.save(save(2)).unwrap();
        drop(saves);
        assert_eq!(folders.open().unwrap().saved(), save(2));
    }

    #[test]
    fn leaves_strange_files_alone() {
        let folders = Folders::new("strange");
        fs::create_dir_all(folders.own()).unwrap();
        fs::write(folders.own().join(SAVE), b"something else").unwrap();
        assert!(folders.open().is_err());
        assert_eq!(fs::read(folders.own().join(SAVE)).unwrap(), b"something else");
    }

    #[test]
    fn a_state_belongs_to_a_game_and_a_save() {
        let folders = Folders::new("state");
        let keep = || {
            let mut saves = folders.open().unwrap();
            saves.save(save(1)).unwrap();
            saves.keep_state(b"machine").unwrap();
        };
        keep();
        assert_eq!(folders.open().unwrap().take_state().as_deref(), Some(b"machine".as_slice()));
        assert_eq!(folders.open().unwrap().take_state(), None, "only once");

        keep();
        fs::write(folders.own().join(SAVE), save(3)).unwrap();
        assert_eq!(folders.open().unwrap().take_state(), None, "another save");

        keep();
        fs::write(folders.files().join(GAME), b"a newer game").unwrap();
        assert_eq!(folders.open().unwrap().take_state(), None, "another game");

        keep();
        fs::write(folders.files().join(LIBRARY), b"another").unwrap();
        assert_eq!(folders.open().unwrap().take_state(), None, "another emulator");
    }

    #[test]
    fn one_at_a_time() {
        let folders = Folders::new("lock");
        let first = folders.open().unwrap();
        let path = folders.own().join("lock");
        assert!(lock(&path, Duration::ZERO).is_err());
        drop(first);
        assert!(lock(&path, Duration::ZERO).is_ok());
    }
}
