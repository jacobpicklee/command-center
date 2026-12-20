use super::*;
use crate::testing::{Folder, Server, file, gzip, listen, noise};
use std::sync::Arc;
use std::time::Instant;

struct Case {
    game: Folder,
    server: Server,
    files: Vec<GameFile>,
    contents: Vec<(&'static str, Vec<u8>)>,
}

impl Case {
    /// Three files of a game, one of them in a folder, and nothing installed.
    fn new() -> Case {
        Case::of(vec![
            ("Game.exe", noise(30_000, 1)),
            ("data/default/big.mf", noise(90_000, 2)),
            ("etc/a.cfg", b"a".to_vec()),
        ])
    }

    fn of(contents: Vec<(&'static str, Vec<u8>)>) -> Case {
        let server = Server::new(&contents.iter().map(|(path, c)| (*path, c.as_slice())).collect::<Vec<_>>());
        let files = contents.iter().map(|(path, c)| file(path, c)).collect();
        Case { game: Folder::new(), server, files, contents }
    }

    fn check(&self) -> Check {
        let data = Folder::new();
        let (memory, stop) = (data.path().join("t.json"), AtomicBool::new(false));
        let files = self.files.clone();
        crate::files::check_in(self.game.path(), &memory, files, &self.server, &stop, &listen().0).unwrap()
    }

    fn update(&self) -> Result<()> {
        self.update_with(&self.check(), &|_| Some(u64::MAX), &|_| Ok(false))
    }

    fn update_with(
        &self,
        check: &Check,
        free: &dyn Fn(&Path) -> Option<u64>,
        running: &dyn Fn(&Path) -> windows::core::Result<bool>,
    ) -> Result<()> {
        let outside = Outside { net: &self.server, free, running };
        update_in(self.game.path(), check, &outside, &AtomicBool::new(false), &listen().0)
    }

    /// The game is complete, and nothing else is there.
    fn assert_complete(&self) {
        for (path, contents) in &self.contents {
            assert!(self.game.read(path).as_ref() == Some(contents), "{path}");
        }
        let mut expected: Vec<&str> = self.contents.iter().map(|c| c.0).collect();
        expected.sort();
        assert_eq!(self.game.files(), expected);
        assert!(!self.game.path().join(".update").exists());
        assert!(self.check().outdated.is_empty());
    }

    /// What is in the folder besides `.update`.
    fn installed(&self) -> Vec<String> {
        self.game.files().into_iter().filter(|path| !path.starts_with(".update")).collect()
    }

    /// How many files wait in `.update`, and how many are not finished there.
    fn staged(&self) -> (usize, usize) {
        let all: Vec<String> = self.game.files().into_iter().filter(|path| path.starts_with(".update")).collect();
        let parts = all.iter().filter(|path| path.ends_with(".part")).count();
        (all.len() - parts, parts)
    }
}

fn why(result: Result<()>) -> String {
    match result {
        Err(Error::Failed(why)) => why,
        other => panic!("{other:?}"),
    }
}

#[test]
fn installs_into_an_empty_folder() {
    let case = Case::new();
    case.update().unwrap();
    case.assert_complete();
}

#[test]
fn installs_where_there_is_no_folder() {
    let case = Case::new();
    let folder = case.game.path().join("new/game");
    let check = Check { files: 3, outdated: case.files.clone(), bytes: 0 };
    let outside = Outside { net: &case.server, free: &|_| None, running: &|_| Ok(false) };
    update_in(&folder, &check, &outside, &AtomicBool::new(false), &listen().0).unwrap();
    assert!(case.game.read("new/game/data/default/big.mf").as_ref() == Some(&case.contents[1].1));
}

#[test]
fn only_what_changed_and_never_the_users_files() {
    let case = Case::new();
    case.game.write("game.EXE", &case.contents[0].1);
    case.game.write("data/default/big.mf", b"an older version");
    case.game.write("data/default/mine.txt", b"mine");
    case.game.write("screenshots/a.png", b"mine too");
    case.update().unwrap();
    assert_eq!(case.server.downloaded(), ["data/default/big.mf", "etc/a.cfg"]);
    assert_eq!(
        case.game.files(),
        ["data/default/big.mf", "data/default/mine.txt", "etc/a.cfg", "game.EXE", "screenshots/a.png"]
    );
    assert_eq!(case.game.read("data/default/mine.txt").unwrap(), b"mine");
    assert_eq!(case.game.read("screenshots/a.png").unwrap(), b"mine too");
    assert!(case.check().outdated.is_empty());
}

#[test]
fn nothing_to_do() {
    let case = Case::new();
    case.update().unwrap();
    case.server.downloaded();
    case.update().unwrap();
    assert!(case.server.downloaded().is_empty());
}

#[test]
fn a_read_only_file_is_replaced() {
    let case = Case::new();
    case.game.write("etc/a.cfg", b"old");
    let path = case.game.path().join("etc/a.cfg");
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    case.update().unwrap();
    case.assert_complete();
}

#[test]
fn damaged_once_is_fetched_again() {
    let mut case = Case::new();
    let good = gzip(&case.contents[1].1);
    let cut = good[..good.len() / 2].to_vec();
    case.server.answer("data/default/big.mf", vec![cut, gzip(b"something else"), good]);
    case.update().unwrap();
    assert_eq!(case.server.downloaded().iter().filter(|path| path.ends_with("big.mf")).count(), 3);
    case.assert_complete();
}

#[test]
fn damaged_always_changes_nothing() {
    for wrong in [gzip(b"something else"), b"<html>an error page</html>".to_vec(), Vec::new()] {
        let mut case = Case::new();
        case.game.write("Game.exe", b"old");
        case.server.answer("etc/a.cfg", vec![wrong]);
        let why = why(case.update());
        assert!(why.starts_with("etc/a.cfg arrived damaged 3 times"), "{why}");
        assert_eq!(case.server.downloaded().iter().filter(|path| *path == "etc/a.cfg").count(), 3);
        assert_eq!(case.installed(), ["Game.exe"]);
        assert_eq!(case.game.read("Game.exe").unwrap(), b"old");
        assert_eq!(case.staged().1, 0, "nothing unfinished stays");
    }
}

#[test]
fn a_cut_connection_keeps_what_is_finished() {
    let mut case = Case::new();
    let staging = case.game.path().join(".update");
    case.server.on_piece = Some(Box::new(move |url, sent| {
        if !url.ends_with("big.mf") || sent < 40_000 {
            return Ok(());
        }
        // Not before the other two have arrived.
        let whole =
            || fs::read_dir(&staging).unwrap().filter(|e| e.as_ref().unwrap().path().extension().is_none()).count();
        let deadline = Instant::now() + Duration::from_secs(20);
        while whole() < 2 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(cc_net::Error::Offline("cut".into()))
    }));
    assert_eq!(why(case.update()), "No connection: cut");
    assert!(case.installed().is_empty());
    assert_eq!(case.staged(), (2, 0));

    case.server.on_piece = None;
    case.server.downloaded();
    let check = case.check();
    assert_eq!((check.outdated.len(), check.bytes), (3, gzip(&case.contents[1].1).len() as u64));
    case.update().unwrap();
    assert_eq!(case.server.downloaded(), ["data/default/big.mf"]);
    case.assert_complete();
}

#[test]
fn what_waits_is_checked_before_it_is_used() {
    let case = Case::new();
    let staging = Staging::create(case.game.path()).unwrap();
    fs::write(staging.whole(&case.files[0]), &case.contents[0].1).unwrap();
    // As after a power cut: the right size and nothing in it.
    fs::write(staging.whole(&case.files[1]), vec![0; case.contents[1].1.len()]).unwrap();
    fs::write(staging.part(&case.files[2]), b"half").unwrap();
    fs::write(staging.whole(&file("Game.exe", b"of an older update")), b"of an older update").unwrap();
    case.update().unwrap();
    assert_eq!(case.server.downloaded(), ["data/default/big.mf", "etc/a.cfg"]);
    case.assert_complete();
}

#[test]
fn stopped() {
    let mut case = Case::new();
    let stop = Arc::new(AtomicBool::new(false));
    let copy = stop.clone();
    case.server.on_piece = Some(Box::new(move |_, sent| {
        if sent >= 20_000 {
            copy.store(true, Ordering::Relaxed);
        }
        Ok(())
    }));
    let check = case.check();
    let outside = Outside { net: &case.server, free: &|_| None, running: &|_| Ok(false) };
    assert_eq!(update_in(case.game.path(), &check, &outside, &stop, &listen().0), Err(Error::Stopped));
    assert!(case.installed().is_empty());
    assert_eq!(case.staged().1, 0);

    case.server.on_piece = None;
    case.update().unwrap();
    case.assert_complete();
}

#[test]
fn stopped_at_the_last_moment() {
    let case = Case::new();
    let stop = AtomicBool::new(false);
    let asked = AtomicUsize::new(0);
    // The third question is the last thing before the files move.
    let running = |_: &Path| {
        stop.store(asked.fetch_add(1, Ordering::Relaxed) == 2, Ordering::Relaxed);
        Ok(false)
    };
    let (progress, heard) = listen();
    let outside = Outside { net: &case.server, free: &|_| None, running: &running };
    assert_eq!(update_in(case.game.path(), &case.check(), &outside, &stop, &progress), Err(Error::Stopped));
    assert!(case.installed().is_empty());
    assert_eq!(case.staged(), (3, 0));
    assert!(!heard.lock().unwrap().contains(&Progress::Installing));
}

#[test]
fn not_enough_space() {
    let case = Case::new();
    let why = why(case.update_with(&case.check(), &|_| Some(10 << 20), &|_| Ok(false)));
    assert_eq!(why, "There is not enough space on the disk. 55 MB more is needed");
    assert!(case.server.downloaded().is_empty() && case.installed().is_empty());
}

#[test]
fn space_for_the_old_and_the_new_files() {
    let case = Case::new();
    case.game.write("etc/a.cfg", &vec![0; 5 << 20]);
    let check = case.check();
    let free = SPARE + (4 << 20);
    assert!(case.update_with(&check, &|_| Some(free), &|_| Ok(false)).is_err(), "tiny download, big file");
    assert_eq!(case.update_with(&check, &|_| Some(free + (2 << 20)), &|_| Ok(false)), Ok(()));
}

#[test]
fn windows_knows_the_free_space() {
    let folder = Folder::new();
    assert!(free_space(folder.path()).unwrap() > 0);
    assert!(free_space(&fs::canonicalize(folder.path()).unwrap()).unwrap() > 0);
}

#[test]
fn sentences_about_the_disk() {
    assert_eq!([1, 1 << 20, (1 << 20) + 1].map(amount), ["1 MB", "1 MB", "2 MB"]);
    assert_eq!([1000 << 20, 1 << 30, (1 << 30) + 1].map(amount), ["1.0 GB", "1.0 GB", "1.1 GB"]);
    assert!(disk(&io::Error::from_raw_os_error(112)).starts_with("The disk is full"));
    assert!(disk(&io::Error::from_raw_os_error(5)).starts_with("The download cannot be saved"));
}

#[test]
fn not_while_the_game_runs() {
    let case = Case::new();
    let check = case.check();
    assert!(why(case.update_with(&check, &|_| None, &|_| Ok(true))).starts_with("Close the game first"));
    assert!(case.server.downloaded().is_empty() && case.game.files().is_empty());
    let unknown = |_: &Path| Err(windows::Win32::Foundation::E_FAIL.into());
    assert!(case.update_with(&check, &|_| None, &unknown).is_err(), "better safe");
}

#[test]
fn the_game_was_started_meanwhile() {
    for started_after in [1, 2] {
        let case = Case::new();
        let asked = AtomicUsize::new(0);
        let running = |_: &Path| Ok(asked.fetch_add(1, Ordering::Relaxed) >= started_after);
        assert!(why(case.update_with(&case.check(), &|_| None, &running)).starts_with("Close the game first"));
        assert!(case.installed().is_empty());
        assert_eq!(case.staged(), (3, 0));

        case.server.downloaded();
        case.update().unwrap();
        assert!(case.server.downloaded().is_empty(), "everything was there");
        case.assert_complete();
    }
}

#[test]
fn no_path_leaves_the_folder() {
    let outer = Folder::new();
    outer.write("victim", b"precious");
    let folder = outer.path().join("game");
    for path in ["../victim", "a/../../victim", r"..\victim", "/victim", ".update/x", "victim:stream", "a/NUL"] {
        let mut server = Server::default();
        server.answer(path, vec![gzip(b"bad")]);
        let check = Check { files: 2, outdated: vec![file("fine", b"fine"), file(path, b"bad")], bytes: 0 };
        let outside = Outside { net: &server, free: &|_| None, running: &|_| Ok(false) };
        assert!(update_in(&folder, &check, &outside, &AtomicBool::new(false), &listen().0).is_err(), "{path}");
        assert!(server.downloaded().is_empty());
        assert_eq!(outer.files(), ["victim"], "{path}");
        assert_eq!(outer.read("victim").unwrap(), b"precious");
    }
}

#[test]
fn links_do_not_lead_out() {
    for link in ["data", ".update"] {
        let (case, elsewhere) = (Case::new(), Folder::new());
        elsewhere.write("default/big.mf", b"precious");
        case.game.link(link, elsewhere.path());
        assert!(why(case.update()).contains("is a link to somewhere else"));
        assert_eq!(elsewhere.files(), ["default/big.mf"]);
        assert_eq!(elsewhere.read("default/big.mf").unwrap(), b"precious");
        assert!(case.game.read("Game.exe").is_none() && case.game.read("etc/a.cfg").is_none());
    }
}

#[test]
fn a_folder_in_the_way() {
    let case = Case::new();
    case.game.write("etc/a.cfg/mine.txt", b"mine");
    assert!(why(case.update()).contains("There is a folder where a file"));
    assert_eq!(case.installed(), ["etc/a.cfg/mine.txt"]);
}

#[test]
fn a_file_in_use_changes_nothing() {
    let case = Case::new();
    case.game.write("Game.exe", b"old");
    case.game.write("etc/a.cfg", b"old");
    let check = case.check();
    let open = File::options().read(true).share_mode(1).open(case.game.path().join("etc/a.cfg")).unwrap();
    let why = why(case.update_with(&check, &|_| None, &|_| Ok(false)));
    assert!(why.starts_with("Cannot replace etc/a.cfg: "), "{why}");
    assert_eq!(case.installed(), ["Game.exe", "etc/a.cfg"]);
    assert_eq!(case.game.read("Game.exe").unwrap(), b"old");
    drop(open);
    case.server.downloaded();
    case.update().unwrap();
    assert!(case.server.downloaded().is_empty());
    case.assert_complete();
}

/// However many files were moved before it was cut off, the next check and update make the game whole.
#[test]
fn cut_off_while_moving() {
    for moved in 0..=3 {
        let case = Case::new();
        for (path, _) in &case.contents {
            case.game.write(path, b"old");
        }
        let check = case.check();
        let asked = AtomicUsize::new(0);
        let running = |_: &Path| Ok(asked.fetch_add(1, Ordering::Relaxed) == 2);
        assert!(case.update_with(&check, &|_| None, &running).is_err());
        let root = fs::canonicalize(case.game.path()).unwrap();
        let moves = prepare(&root, &Staging::at(&root), &case.files).unwrap();
        for (_, from, to) in moves.iter().take(moved) {
            move_into_place(from, to).unwrap();
        }

        case.server.downloaded();
        let check = case.check();
        assert_eq!((check.outdated.len(), check.bytes), (3 - moved, 0));
        case.update_with(&check, &|_| None, &|_| Ok(false)).unwrap();
        assert!(case.server.downloaded().is_empty());
        case.assert_complete();
    }
}

#[test]
fn two_files_with_the_same_contents() {
    let case = Case::of(vec![("a", b"same".to_vec()), ("b/a", b"same".to_vec())]);
    case.update().unwrap();
    case.assert_complete();
}

#[test]
fn one_update_at_a_time() {
    let case = Case::new();
    let folder = case.game.path();
    let updating = Updating::start(folder).unwrap();
    assert!(case.update().is_err());
    assert_eq!(unless_updating(folder, || 1), None, "the game does not start either");
    drop(updating);
    assert_eq!(unless_updating(folder, || 1), Some(1));
    case.update().unwrap();
}

#[test]
fn progress_goes_up_and_ends_complete() {
    let mut case = Case::new();
    let good = gzip(&case.contents[1].1);
    let damaged = [&good[..good.len() - 8], &[0; 8]].concat();
    case.server.answer("data/default/big.mf", vec![damaged, good]);
    case.server.on_piece = Some(Box::new(|_, _| {
        std::thread::sleep(Duration::from_millis(5));
        Ok(())
    }));
    let check = case.check();
    let (progress, heard) = listen();
    let outside = Outside { net: &case.server, free: &|_| None, running: &|_| Ok(false) };
    let began = Instant::now();
    update_in(case.game.path(), &check, &outside, &AtomicBool::new(false), &progress).unwrap();
    let most = began.elapsed().as_millis() / 200 + 3;
    let heard = heard.lock().unwrap();
    assert!(heard.len() as u128 <= most && heard.len() > 3, "{heard:?}");
    let mut before = (0, 0);
    for (i, progress) in heard.iter().enumerate() {
        match *progress {
            Progress::Downloading { done, of, bytes, of_bytes } => {
                assert!(done >= before.0 && bytes >= before.1 && bytes <= of_bytes && of == 3, "{heard:?}");
                before = (done, bytes);
            }
            Progress::Installing => assert_eq!(i, heard.len() - 1),
            Progress::Checking { .. } => panic!("{heard:?}"),
        }
    }
    assert_eq!(before, (3, check.bytes));
}
