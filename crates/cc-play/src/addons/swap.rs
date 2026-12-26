//! Puts an addon's folders in place, all of them or none. New ones are unpacked and old ones wait beside `AddOns`,
//! on the same drive, so that only names change at the end.

use super::zip::{clear, unpack};
use crate::{Result, failed, paths, reason};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

const WORK: &str = ".command-center-addons";

/// One game's `Interface\AddOns`.
#[derive(Clone, Debug)]
pub struct Place {
    addons: PathBuf,
    work: PathBuf,
}

impl Place {
    /// `interface` is the folder `Interface` of a game.
    pub fn new(interface: &Path) -> Place {
        Place { addons: interface.join("AddOns"), work: interface.join(WORK) }
    }

    pub fn addons(&self) -> &Path {
        &self.addons
    }

    /// Whether that folder of an addon is there.
    pub fn has(&self, folder: &str) -> bool {
        paths::is_name(folder) && self.addons.join(folder).is_dir()
    }

    /// Where a download goes. Also puts back what was left if the PC went off in the middle.
    pub fn prepare(&self) -> Result<PathBuf> {
        if !self.addons.is_dir() {
            let made = fs::create_dir_all(&self.addons);
            made.or_else(|e| failed(format!("Cannot create the folder for addons: {}", reason(&e))))?;
        }
        paths::make_folder(&self.work)?;
        self.put_back()?;
        clear(&self.work)?;
        paths::make_folder(&self.work)?;
        Ok(self.work.join("download.zip"))
    }

    /// Replaces the folders `old` of an addon with those in `zip`, and says which these are. Some bring along a folder
    /// of another addon: if that is installed, it keeps its own, which `others` lists.
    pub fn replace(&self, zip: &mut File, old: &[String], others: &[String], stop: &AtomicBool) -> Result<Vec<String>> {
        let new_ones = self.work.join("new");
        paths::make_folder(&new_ones)?;
        let mut new = unpack(zip, &new_ones, stop)?;
        let has = |all: &[String], folder: &str| all.iter().any(|f| paths::key(f) == paths::key(folder));
        let is_old = |folder: &str| has(old, folder);
        new.retain(|folder| is_old(folder) || !has(others, folder));
        if new.is_empty() {
            return failed("It is part of another addon that is installed");
        }
        for folder in &new {
            if !is_old(folder) && fs::symlink_metadata(self.addons.join(folder)).is_ok() {
                return failed(format!("The folder {folder} is there already and does not belong to this addon"));
            }
        }
        self.swap(old, &new)?;
        Ok(new)
    }

    pub fn remove(&self, folders: &[String]) -> Result<()> {
        self.prepare()?;
        self.swap(folders, &[])
    }

    fn swap(&self, old: &[String], new: &[String]) -> Result<()> {
        let waiting = self.work.join("old");
        paths::make_folder(&waiting)?;
        let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut moves = Vec::new();
        for folder in old {
            let from = self.addons.join(folder);
            let Ok(found) = fs::symlink_metadata(&from) else { continue };
            if !paths::is_name(folder) || !found.is_dir() || found.file_type().is_symlink() {
                return failed(format!("{folder} is not a normal folder, so it stays as it is"));
            }
            moves.push((folder, from, waiting.join(folder)));
        }
        moves.extend(new.iter().map(|f| (f, self.work.join("new").join(f), self.addons.join(f))));
        for (folder, from, to) in moves {
            if let Err(e) = fs::rename(&from, &to) {
                // Backwards, as a new folder can have the name of an old one.
                for (from, to) in done.iter().rev() {
                    if let Err(e) = fs::rename(to, from) {
                        crate::note(&format!("an addon's folder could not be put back: {e}"));
                    }
                }
                return failed(format!("Cannot replace the folder {folder}: {}", reason(&e)));
            }
            done.push((from, to));
        }
        // It is in place. What cannot be removed goes next time.
        if clear(&self.work).is_err() {
            crate::note("old folders of an addon could not be removed yet");
        }
        Ok(())
    }

    /// An old folder without a new one in its place comes back.
    fn put_back(&self) -> Result<()> {
        let Ok(left) = fs::read_dir(self.work.join("old")) else { return Ok(()) };
        for folder in left.flatten() {
            let place = self.addons.join(folder.file_name());
            if fs::symlink_metadata(&place).is_err() {
                let back = fs::rename(folder.path(), place);
                back.or_else(|e| failed(format!("Cannot put back the folder of an addon: {}", reason(&e))))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::zip::tests::zip;
    use super::*;
    use crate::testing::Folder;

    fn replace(folder: &Folder, files: &[(&str, &[u8])], old: &[&str]) -> Result<Vec<String>> {
        let place = Place::new(folder.path());
        let path = place.prepare().unwrap();
        fs::write(&path, zip(files)).unwrap();
        let old: Vec<String> = old.iter().map(|o| o.to_string()).collect();
        let result = place.replace(&mut File::open(&path).unwrap(), &old, &["Theirs".into()], &AtomicBool::new(false));
        if result.is_err() {
            clear(&place.work).unwrap();
        }
        result
    }

    #[test]
    fn new_folders_take_the_place_of_old_ones() {
        let folder = Folder::new();
        folder.write("AddOns/Other/x", b"");
        assert_eq!(replace(&folder, &[("A/1", b"one"), ("B/1", b"")], &[]).unwrap(), ["A", "B"]);
        assert_eq!(replace(&folder, &[("a/2", b"two"), ("C/1", b"")], &["A", "B", "Gone"]).unwrap(), ["C", "a"]);
        assert_eq!(folder.files(), ["AddOns/C/1", "AddOns/Other/x", "AddOns/a/2"]);
        assert!(!folder.path().join(WORK).exists());

        let place = Place::new(folder.path());
        place.remove(&["a".into(), "C".into()]).unwrap();
        assert_eq!(folder.files(), ["AddOns/Other/x"]);
        assert!(place.remove(&["../AddOns".into()]).is_err());
        assert!(!place.has("..") && !place.has("../AddOns/Other") && !place.has("a") && place.has("Other"));
    }

    #[test]
    fn folders_of_others_are_left_alone() {
        let folder = Folder::new();
        folder.write("AddOns/A/old", b"");
        folder.write("AddOns/Other/x", b"");
        assert!(replace(&folder, &[("A/new", b""), ("OTHER/x", b"")], &["A"]).is_err());
        assert_eq!(folder.files(), ["AddOns/A/old", "AddOns/Other/x"]);

        let elsewhere = Folder::new();
        elsewhere.write("mine", b"");
        folder.link(r"AddOns\Link", elsewhere.path());
        assert!(replace(&folder, &[("Link/x", b"")], &["A", "Link"]).is_err());
        assert_eq!(elsewhere.files(), ["mine"]);
        assert!(folder.read("AddOns/A/old").is_some());
        fs::remove_dir(folder.path().join("AddOns/Link")).unwrap();
    }

    #[test]
    fn another_addon_keeps_its_folder() {
        let folder = Folder::new();
        folder.write("AddOns/Theirs/x", b"");
        assert_eq!(replace(&folder, &[("A/new", b""), ("THEIRS/new", b"")], &[]).unwrap(), ["A"]);
        assert_eq!(folder.files(), ["AddOns/A/new", "AddOns/Theirs/x"]);
        assert!(replace(&folder, &[("Theirs/new", b"")], &[]).is_err());
        assert_eq!(replace(&folder, &[("Theirs/new", b"")], &["Theirs"]).unwrap(), ["Theirs"], "shared by both");
    }

    #[test]
    fn a_folder_in_use_undoes_everything() {
        let folder = Folder::new();
        folder.write("AddOns/A/old", b"");
        folder.write("AddOns/B/old", b"");
        // Windows does not move a folder with an open file in it.
        let open = File::open(folder.path().join("AddOns/B/old")).unwrap();
        assert!(replace(&folder, &[("A/new", b""), ("B/new", b"")], &["A", "B"]).is_err());
        drop(open);
        assert_eq!(folder.files(), ["AddOns/A/old", "AddOns/B/old"]);
    }

    #[test]
    fn what_an_interruption_left_is_put_back() {
        let folder = Folder::new();
        folder.write("AddOns/A/new", b"");
        for old in ["A/old", "B/old"] {
            folder.write(&format!("{WORK}/old/{old}"), b"");
        }
        Place::new(folder.path()).prepare().unwrap();
        assert_eq!(folder.files(), ["AddOns/A/new", "AddOns/B/old"]);
    }
}
