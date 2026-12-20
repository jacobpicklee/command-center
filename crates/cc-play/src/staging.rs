//! `.update` in the game's folder, where files wait until all of them are there. Only whole and checked files lose the
//! `.part` at the end of their name.

use crate::{GameFile, Result, paths, sha1};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Staging(PathBuf);

impl Staging {
    /// Looks at what is there, without creating anything.
    pub fn at(root: &Path) -> Staging {
        Staging(root.join(paths::STAGING))
    }

    pub fn create(root: &Path) -> Result<Staging> {
        let staging = Staging::at(root);
        paths::make_folder(&staging.0)?;
        Ok(staging)
    }

    /// Where `file` waits once it is complete.
    pub fn whole(&self, file: &GameFile) -> PathBuf {
        self.0.join(name(file))
    }

    pub fn part(&self, file: &GameFile) -> PathBuf {
        self.0.join(name(file) + ".part")
    }

    /// Removes everything else that an update left here, and then the folder if it is empty.
    pub fn keep_only(&self, files: &[GameFile]) {
        // In a folder that is really somewhere else, nothing is ours.
        if !fs::symlink_metadata(&self.0).is_ok_and(|found| found.is_dir() && !found.file_type().is_symlink()) {
            return;
        }
        let keep: Vec<String> = files.iter().map(name).collect();
        let Ok(entries) = fs::read_dir(&self.0) else { return };
        for entry in entries.flatten() {
            let Ok(found) = entry.file_name().into_string() else { continue };
            if is_ours(&found) && !keep.contains(&found) {
                let _ = fs::remove_file(entry.path());
            }
        }
        if files.is_empty() {
            let _ = fs::remove_dir(&self.0);
        }
    }
}

/// Its contents and its place, as two files can have the same contents. Nothing in it comes from the server as it is.
fn name(file: &GameFile) -> String {
    // FNV-1a, which is the same tomorrow.
    let place = paths::key(&file.path)
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |hash, b| (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{}-{place:016x}", sha1::to_hex(&file.sha1))
}

fn is_ours(name: &str) -> bool {
    let name = name.strip_suffix(".part").unwrap_or(name);
    let hex = |text: &str, length| text.len() == length && text.bytes().all(|b| b.is_ascii_hexdigit());
    name.split_once('-').is_some_and(|(contents, place)| hex(contents, 40) && hex(place, 16))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{Folder, file};

    #[test]
    fn names() {
        let (a, b) = (file("a/x", b"same"), file("b/x", b"same"));
        assert_ne!(name(&a), name(&b));
        assert_eq!(name(&a), name(&file("A/X", b"same")));
        assert!(is_ours(&name(&a)) && is_ours(&(name(&a) + ".part")));
        for other in ["notes.txt", "a-b", ".part", "-", &name(&a)[1..], &(name(&a) + ".txt")] {
            assert!(!is_ours(other), "{other}");
        }
    }

    #[test]
    fn only_our_own_files_go() {
        let folder = Folder::new();
        let (old, new) = (file("a", b"old"), file("a", b"new"));
        for name in [name(&old), name(&new), name(&new) + ".part", "notes.txt".into()] {
            folder.write(&format!(".update/{name}"), b"");
        }
        let staging = Staging::at(folder.path());
        staging.keep_only(std::slice::from_ref(&new));
        let mut left = [format!(".update/{}", name(&new)), ".update/notes.txt".into()];
        left.sort();
        assert_eq!(folder.files(), left);
        staging.keep_only(&[]);
        assert_eq!(folder.files(), [".update/notes.txt"]);
        fs::remove_file(folder.path().join(".update/notes.txt")).unwrap();
        staging.keep_only(&[]);
        assert!(!folder.path().join(".update").exists());
    }

    #[test]
    fn a_link_is_left_alone() {
        let (folder, elsewhere) = (Folder::new(), Folder::new());
        let name = name(&file("a", b""));
        elsewhere.write(&name, b"");
        folder.link(".update", elsewhere.path());
        Staging::at(folder.path()).keep_only(&[]);
        assert_eq!(elsewhere.files(), [name]);
        assert!(Staging::create(folder.path()).is_err());
    }
}
