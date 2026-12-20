//! Comparing the installed files with the ones the server lists, and fetching those that differ.

use crate::memory::Memory;
use crate::net::Source;
use crate::progress::{Reporter, for_each};
use crate::sha1::{self, Digest, Stamp};
use crate::staging::Staging;
use crate::update::{self, Outside};
use crate::{Game, GameFile, Result, account, failed, note, paths, process, reason, run};
use cc_base::Callback;
use cc_net::Client;
use std::cmp::Reverse;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

/// What [`check`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Check {
    /// How many files the game has.
    pub files: usize,
    /// Missing or different. Nothing to do if empty.
    pub outdated: Vec<GameFile>,
    /// How much there is to download.
    pub bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    Checking {
        done: usize,
        of: usize,
    },
    Downloading {
        /// Files that are finished.
        done: usize,
        of: usize,
        bytes: u64,
        of_bytes: u64,
    },
    /// Everything is here and checked, and moves into the game's folder. Stopping has no effect any more.
    Installing,
}

/// Compares every file with what the server lists for `account`. Progress comes at most five times a second.
pub fn check(game: &dyn Game, account: &str, stop: &AtomicBool, progress: &Callback<Progress>) -> Result<Check> {
    let token = account::token(game.id(), account)?;
    let net = Client::new()?;
    let files = game.files(&net, &token)?;
    check_in(&run::folder(game)?, &memory_of(game), files, &net, stop, progress)
}

/// Makes the next [`check`] read every file again, also those that look unchanged.
pub fn forget_checked(game: &dyn Game) {
    if let Err(e) = fs::remove_file(memory_of(game))
        && e.kind() != ErrorKind::NotFound
    {
        note(&format!("cannot forget which files were checked: {}", reason(&e)));
    }
}

/// Downloads what `check` found. The game's folder changes only once every file is here and checked. Refuses while the
/// game is running. What was already downloaded is kept for the next time.
pub fn update(game: &dyn Game, check: &Check, stop: &AtomicBool, progress: &Callback<Progress>) -> Result<()> {
    let outside = Outside { net: &Client::new()?, free: &update::free_space, running: &process::runs_in };
    update::update_in(&run::folder(game)?, check, &outside, stop, progress)
}

fn memory_of(game: &dyn Game) -> PathBuf {
    cc_base::data_dir().join("games").join(format!("{}.json", game.id()))
}

/// A file that has to be read.
struct Unread {
    index: usize,
    path: PathBuf,
    size: u64,
}

pub(crate) fn check_in(
    folder: &Path,
    memory: &Path,
    files: Vec<GameFile>,
    net: &dyn Source,
    stop: &AtomicBool,
    progress: &Callback<Progress>,
) -> Result<Check> {
    paths::check(&files)?;
    let reporter = Reporter::new(progress);
    let known = Memory::load(memory);
    let mut remember = Memory::default();
    let mut digests: Vec<Option<Digest>> = vec![None; files.len()];
    let mut unread = Vec::new();
    for (index, file) in files.iter().enumerate() {
        let (path, key) = (paths::join(folder, &file.path), paths::key(&file.path));
        match fs::metadata(&path) {
            Ok(found) if found.is_file() => {
                let stamp = Stamp::of(&found);
                digests[index] = known.get(&key, stamp);
                match digests[index] {
                    Some(digest) => remember.set(key, stamp, digest),
                    None => unread.push(Unread { index, path, size: stamp.size }),
                }
            }
            Ok(_) => {}
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {}
            Err(e) => return failed(format!("Cannot read {}: {}", file.path, reason(&e))),
        }
    }

    // The biggest first, so that the threads end at about the same time.
    unread.sort_by_key(|file| Reverse(file.size));
    let done = AtomicUsize::new(files.len() - unread.len());
    let now = || Progress::Checking { done: done.load(Ordering::Relaxed), of: files.len() };
    reporter.tell(now);
    let results = Mutex::new((&mut digests, &mut remember));
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let buffer = || vec![0; 1 << 20];
    let read = for_each(threads, &unread, stop, buffer, |buffer, file, halt| {
        let (digest, stamp) = sha1::of_file(&file.path, buffer, halt)?;
        {
            let mut results = results.lock().unwrap_or_else(|e| e.into_inner());
            results.0[file.index] = Some(digest);
            if let Some(stamp) = stamp {
                results.1.set(paths::key(&files[file.index].path), stamp, digest);
            }
        }
        done.fetch_add(1, Ordering::Relaxed);
        reporter.tell(now);
        Ok(())
    });
    // Also after a stop, so that the next check goes on from here.
    if let Err(e) = remember.save(memory) {
        note(&format!("cannot remember which files were checked: {}", reason(&e)));
    }
    read?;

    let count = files.len();
    let is_right = |(file, digest): &(GameFile, Option<Digest>)| *digest == Some(file.sha1);
    let outdated: Vec<GameFile> =
        files.into_iter().zip(digests).filter(|found| !is_right(found)).map(|found| found.0).collect();
    let bytes = AtomicU64::new(0);
    let staging = Staging::at(folder);
    for_each(
        update::THREADS,
        &outdated,
        stop,
        || (),
        |_, file, _| {
            // Whether what an earlier update left is right shows when it is used.
            if !staging.whole(file).is_file() {
                bytes.fetch_add(update::size(net, file)?, Ordering::Relaxed);
            }
            Ok(())
        },
    )?;
    if outdated.is_empty() {
        update::tidy(folder);
    }
    reporter.tell_always(Progress::Checking { done: count, of: count });
    Ok(Check { files: count, outdated, bytes: bytes.into_inner() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Error;
    use crate::testing::{Folder, Server, file, gzip, listen};
    use std::time::{Duration, SystemTime};

    struct Case {
        game: Folder,
        data: Folder,
        server: Server,
    }

    impl Case {
        fn new(server: Server) -> Case {
            Case { game: Folder::new(), data: Folder::new(), server }
        }
        fn memory(&self) -> PathBuf {
            self.data.path().join("games/test.json")
        }
        fn check(&self, files: &[GameFile]) -> Result<Check> {
            self.check_until(files, false)
        }
        fn check_until(&self, files: &[GameFile], stop: bool) -> Result<Check> {
            let stop = AtomicBool::new(stop);
            check_in(self.game.path(), &self.memory(), files.to_vec(), &self.server, &stop, &listen().0)
        }
    }

    #[test]
    fn finds_what_is_missing_or_different() {
        let case = Case::new(Server::new(&[("changed", b"new"), ("sub/missing", b"missing"), ("folder", b"x")]));
        case.game.write("right", b"right");
        case.game.write("sub/RIGHT.dll", b"also right");
        case.game.write("changed", b"old");
        case.game.write("folder/inside", b"the user's");
        let files = [
            file("right", b"right"),
            file("changed", b"new"),
            file("sub/right.dll", b"also right"),
            file("sub/missing", b"missing"),
            file("folder", b"x"),
        ];
        let before = case.game.files();
        let found = case.check(&files).unwrap();
        assert_eq!(found.files, 5);
        assert_eq!(found.outdated, [files[1].clone(), files[3].clone(), files[4].clone()]);
        let sizes = [&b"new"[..], b"missing", b"x"].map(|contents| gzip(contents).len() as u64);
        assert_eq!(found.bytes, sizes.iter().sum::<u64>());
        assert_eq!(case.game.files(), before, "checking changes nothing");
    }

    #[test]
    fn a_folder_that_is_not_there() {
        let case = Case::new(Server::new(&[("a", b"a")]));
        let (folder, stop) = (case.game.path().join("not yet"), AtomicBool::new(false));
        let files = vec![file("a", b"a")];
        let found = check_in(&folder, &case.memory(), files, &case.server, &stop, &listen().0).unwrap();
        assert_eq!((found.files, found.outdated.len()), (1, 1));
        assert!(!folder.exists());
    }

    fn set_time(path: &Path, seconds: u64) {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(seconds);
        fs::File::options().write(true).open(path).unwrap().set_modified(time).unwrap();
    }

    #[test]
    fn only_changed_files_are_read_again() {
        let case = Case::new(Server::new(&[("a", b"one")]));
        let (path, files) = (case.game.path().join("a"), [file("a", b"one")]);
        case.game.write("a", b"one");
        set_time(&path, 1_000_000_000);
        assert!(case.check(&files).unwrap().outdated.is_empty());

        // Nobody can see this change without reading, which shows that nothing was read.
        case.game.write("a", b"two");
        set_time(&path, 1_000_000_000);
        assert!(case.check(&files).unwrap().outdated.is_empty());
        set_time(&path, 1_000_000_001);
        assert_eq!(case.check(&files).unwrap().outdated.len(), 1);

        case.game.write("a", b"one");
        set_time(&path, 1_000_000_001);
        assert_eq!(case.check(&files).unwrap().outdated.len(), 1, "still remembered as wrong");
        fs::remove_file(case.memory()).unwrap();
        assert!(case.check(&files).unwrap().outdated.is_empty());
    }

    #[test]
    fn a_wrong_list_is_refused_whole() {
        let case = Case::new(Server::default());
        case.game.write("a", b"a");
        assert!(case.check(&[file("a", b"a"), file("../b", b"b")]).is_err());
        assert!(case.data.files().is_empty(), "not even looked at");
    }

    #[test]
    fn stopped_or_not_on_the_server() {
        let case = Case::new(Server::default());
        case.game.write("a", b"a");
        assert_eq!(case.check_until(&[file("a", b"a")], true), Err(Error::Stopped));
        let Err(Error::Failed(why)) = case.check(&[file("b", b"b")]) else { panic!() };
        assert!(why.contains("b: The server answered with error 404"), "{why}");
    }

    #[test]
    fn progress_ends_complete() {
        let case = Case::new(Server::default());
        let names: Vec<String> = (0..50).map(|i| format!("f{i}")).collect();
        names.iter().for_each(|name| case.game.write(name, name.as_bytes()));
        let files = names.iter().map(|name| file(name, name.as_bytes())).collect();
        let (progress, heard) = listen();
        check_in(case.game.path(), &case.memory(), files, &case.server, &AtomicBool::new(false), &progress).unwrap();
        let heard = heard.lock().unwrap();
        assert_eq!(heard.first(), Some(&Progress::Checking { done: 0, of: 50 }));
        assert_eq!(heard.last(), Some(&Progress::Checking { done: 50, of: 50 }));
    }
}
