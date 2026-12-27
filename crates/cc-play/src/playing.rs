//! How long somebody has played on this PC: the time a game was in front.

use crate::{GAMES, process};
use cc_base::{from_wide, log};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_SZ, RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows::core::{PCWSTR, PWSTR, w};

/// Where Windows writes down every game it has noticed, for its Game Mode. It adds a new one when it starts.
const NOTICED: PCWSTR = w!(r"System\GameConfigStore\Children");
const EXE: PCWSTR = w!("MatchedExeFullPath");

/// Whether Windows takes this program for a game, or we do.
pub fn is_game(exe: &Path) -> bool {
    let exe = exe.to_string_lossy();
    noticed(|game| same(game, &exe))
        || GAMES.iter().filter_map(|game| game.folder()).any(|folder| is_inside(&exe, &folder.to_string_lossy()))
}

fn same(one: &str, other: &str) -> bool {
    one.to_uppercase() == other.to_uppercase()
}

fn is_inside(exe: &str, folder: &str) -> bool {
    exe.to_uppercase().starts_with(&process::start_of(folder))
}

/// Whether `wanted` is true for one of them.
fn noticed(wanted: impl Fn(&str) -> bool) -> bool {
    let mut list = HKEY::default();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, NOTICED, None, KEY_READ, &mut list) } != ERROR_SUCCESS {
        return false;
    }
    let mut path = vec![0u16; 1024];
    let mut found = false;
    for index in 0.. {
        let mut name = [0u16; 256];
        let mut length = name.len() as u32;
        let to = Some(PWSTR(name.as_mut_ptr()));
        if unsafe { RegEnumKeyExW(list, index, to, &mut length, None, None, None, None) } != ERROR_SUCCESS {
            break;
        }
        let mut size = (path.len() * 2) as u32;
        let to = Some(path.as_mut_ptr().cast());
        // Many entries have no path. Those are about games that are not here.
        let read = unsafe { RegGetValueW(list, PCWSTR(name.as_ptr()), EXE, RRF_RT_REG_SZ, None, to, Some(&mut size)) };
        if read == ERROR_SUCCESS && wanted(&from_wide(&path)) {
            found = true;
            break;
        }
    }
    let _ = unsafe { RegCloseKey(list) };
    found
}

/// Since Windows started, without the time the PC slept.
pub fn awake() -> Duration {
    let mut time = 0;
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut time) };
    // In steps of 100 ns.
    Duration::from_micros(time / 10)
}

/// Adds up the time. It knows nothing about windows and clocks: `now` is always [`awake`].
pub struct Played {
    /// Without what is still going on.
    before: Duration,
    front: Option<Front>,
    /// The last game, so that nobody has to be asked again when it comes back to the front.
    game: Option<PathBuf>,
}

struct Front {
    exe: PathBuf,
    /// Up to here it is in `before`.
    since: Duration,
    is_game: bool,
}

impl Played {
    pub fn new(before: Duration) -> Played {
        Played { before, front: None, game: None }
    }

    /// This program came to the front, or nothing did. Whether that is a change.
    pub fn front(&mut self, exe: Option<&Path>, now: Duration) -> bool {
        if self.front.as_ref().map(|front| front.exe.as_path()) == exe {
            return false;
        }
        self.count(now);
        self.front = exe.map(|exe| {
            let is_game = self.game.as_deref() == Some(exe);
            Front { exe: exe.into(), since: now, is_game }
        });
        true
    }

    /// What is in front, if it is not known to be a game.
    pub fn stranger(&self) -> Option<&Path> {
        self.front.as_ref().filter(|front| !front.is_game).map(|front| front.exe.as_path())
    }

    /// It is a game, and was one since it came to the front. False if that is over.
    pub fn is_game(&mut self, exe: &Path) -> bool {
        let Some(front) = self.front.as_mut().filter(|front| front.exe == exe) else { return false };
        front.is_game = true;
        self.game = Some(exe.into());
        true
    }

    pub fn is_playing(&self) -> bool {
        self.front.as_ref().is_some_and(|front| front.is_game)
    }

    /// All of it, up to now.
    pub fn count(&mut self, now: Duration) -> Duration {
        if let Some(front) = self.front.as_mut().filter(|front| front.is_game) {
            self.before += now.saturating_sub(front.since);
            front.since = now;
        }
        self.before
    }

    /// Somebody knows better, as when the file was lost.
    pub fn at_least(&mut self, time: Duration) {
        self.before = self.before.max(time);
    }
}

/// Zero without a file, or with a damaged one.
pub fn read(file: &Path) -> Duration {
    let text = fs::read_to_string(file).unwrap_or_default();
    Duration::from_secs(text.trim().parse::<u32>().unwrap_or(0).into())
}

/// In whole seconds. Never goes back: of two workers, the later one may be done first.
pub fn write(file: &Path, played: Duration) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    if played.as_secs() <= read(file).as_secs() {
        return;
    }
    let new = file.with_extension("new");
    let done: io::Result<()> = (|| {
        fs::create_dir_all(file.parent().unwrap_or(Path::new("")))?;
        fs::write(&new, played.as_secs().to_string())?;
        fs::rename(&new, file)
    })();
    if let Err(e) = done {
        log!("the time played cannot be written down: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    const fn s(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn only_games_count() {
        let (game, other) = (Path::new("game.exe"), Path::new("other.exe"));
        let mut played = Played::new(s(100));
        assert!(played.front(Some(other), s(10)));
        assert!(!played.front(Some(other), s(20)), "the same one");
        assert_eq!((played.count(s(50)), played.is_playing()), (s(100), false));
        assert!(played.front(Some(game), s(50)));
        assert_eq!(played.stranger(), Some(game));
        assert_eq!(played.count(s(80)), s(100), "nobody knows yet");
        assert!(played.is_game(game));
        assert_eq!((played.stranger(), played.is_playing()), (None, true));
        assert_eq!(played.count(s(80)), s(130), "from when it came to the front");
        assert_eq!(played.count(s(81)), s(131), "nothing counts twice");
        assert!(played.front(Some(other), s(90)));
        assert!(!played.is_game(game), "too late");
        assert_eq!(played.count(s(200)), s(140));
        assert!(played.front(Some(game), s(200)));
        assert!(played.is_playing(), "known by now");
        assert!(played.front(None, s(205)));
        assert_eq!((played.count(s(999)), played.stranger()), (s(145), None));
    }

    #[test]
    fn a_clock_that_goes_back() {
        let mut played = Played::new(s(0));
        played.front(Some(Path::new("game.exe")), s(50));
        played.is_game(Path::new("game.exe"));
        assert_eq!(played.count(s(40)), s(0));
        played.at_least(s(30));
        played.at_least(s(20));
        assert_eq!(played.count(s(41)), s(31));
    }

    #[test]
    fn remembers() {
        let folder = Folder::new();
        let file = folder.path().join("own").join("played.txt");
        assert_eq!(read(&file), s(0));
        write(&file, s(700));
        write(&file, s(600));
        assert_eq!(read(&file), s(700));
        fs::write(&file, "nonsense").unwrap();
        assert_eq!(read(&file), s(0));
    }

    #[test]
    fn this_test_is_no_game() {
        assert!(!is_game(&std::env::current_exe().unwrap()));
        assert!(!is_game(Path::new("")));
        assert!(same(r"C:\Games\Ä.exe", r"c:\games\ä.EXE"));
        assert!(
            is_inside(r"C:\Games\One\a.exe", r"c:\games\one") && !is_inside(r"C:\Games\One2\a.exe", r"C:\Games\One")
        );
        assert!(awake() > s(0) && awake() <= awake());
    }
}
