//! Starting a game and noticing when it ends.

use crate::{Game, Launch, Result, Status, account, failed, note, process, update};
use cc_base::{Callback, no_panic, wide};
use cc_net::Client;
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString, c_void};
use std::fmt;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::PathBuf;
use std::sync::Arc;
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_CONSOLE, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, INFINITE,
    PROCESS_INFORMATION, RegisterWaitForSingleObject, STARTF_USESHOWWINDOW, STARTUPINFOW, TerminateProcess,
    UnregisterWaitEx, WT_EXECUTEONLYONCE,
};
use windows::core::{HSTRING, PWSTR};

/// A started game. Dropping it only stops watching: the game goes on. Do not drop it inside of `on_exit`.
pub struct Running {
    pid: u32,
    _watch: Watch,
}

impl Running {
    pub fn pid(&self) -> u32 {
        self.pid
    }
}

impl fmt::Debug for Running {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.debug_struct("Running").field("pid", &self.pid).finish_non_exhaustive()
    }
}

pub fn status(game: &dyn Game) -> Result<Status> {
    game.status(&Client::new()?)
}

/// Signs `account` in and starts the game. `on_exit` is called once, with the process id, when that process ends.
pub fn start(game: &dyn Game, account: &str, slot: Option<u8>, on_exit: Callback<u32>) -> Result<Running> {
    let (character, most) = game.characters();
    if slot.is_some_and(|slot| slot >= most) {
        return failed(format!("There is no such {character}"));
    }
    let token = account::token(game.id(), account)?;
    let launch = game.launch(&Client::new()?, &token, account, slot)?;
    update::unless_updating(&folder(game)?, || spawn(&launch, "", on_exit))
        .unwrap_or_else(|| failed("The game is being updated"))
}

/// Whether any program from the game's folder runs, whoever started it.
pub fn is_running(game: &dyn Game) -> bool {
    let Some(folder) = game.folder() else { return false };
    process::runs_in(&folder).unwrap_or_else(|e| {
        note(&format!("cannot list the running programs: {e}"));
        false
    })
}

pub(crate) fn folder(game: &dyn Game) -> Result<PathBuf> {
    // A relative one would depend on where we were started.
    game.folder().filter(|folder| folder.is_absolute()).map_or_else(|| failed("Windows has no folder for games"), Ok)
}

/// `arguments` are only for tests.
fn spawn(launch: &Launch, arguments: &str, on_exit: Callback<u32>) -> Result<Running> {
    let Some(environment) = environment(std::env::vars_os(), &launch.environment) else {
        return failed("The server sent something that cannot be handed to the game");
    };
    let (exe, folder) = (HSTRING::from(launch.exe.as_path()), HSTRING::from(launch.folder.as_path()));
    let mut line = wide(&format!("\"{}\" {arguments}", launch.exe.display()));
    // Its console is hidden. A window that the game opens itself is not.
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: 0, // SW_HIDE
        ..Default::default()
    };
    let mut created = PROCESS_INFORMATION::default();
    let mut create = |flags| unsafe {
        CreateProcessW(
            &exe,
            Some(PWSTR(line.as_mut_ptr())),
            None,
            None,
            false,
            flags | CREATE_NEW_CONSOLE | CREATE_UNICODE_ENVIRONMENT,
            Some(environment.as_ptr().cast()),
            &folder,
            &startup,
            &mut created,
        )
    };
    // Out of any job we are in, so that it outlives us. Not every job allows that.
    let result = match create(CREATE_BREAKAWAY_FROM_JOB) {
        Err(e) if e.code() == E_ACCESSDENIED => create(Default::default()),
        other => other,
    };
    if let Err(e) = result {
        return failed(format!("Cannot start the game: {}", e.message()));
    }
    let pid = created.dwProcessId;
    let process = unsafe {
        drop(OwnedHandle::from_raw_handle(created.hThread.0));
        OwnedHandle::from_raw_handle(created.hProcess.0)
    };
    match Watch::start(process, pid, on_exit) {
        Ok(watch) => Ok(Running { pid, _watch: watch }),
        Err(e) => failed(format!("Cannot watch the game: {}", e.message())),
    }
}

/// `None` if a value would end early. `CreateProcessW` wants them sorted, and names are the same in any case.
fn environment(ours: impl Iterator<Item = (OsString, OsString)>, added: &[(&str, String)]) -> Option<Vec<u16>> {
    if added.iter().any(|(_, value)| value.contains('\0')) {
        return None;
    }
    let added = added.iter().map(|(name, value)| (OsString::from(name), OsString::from(value)));
    let all: BTreeMap<String, (OsString, OsString)> =
        ours.chain(added).map(|(name, value)| (name.to_string_lossy().to_uppercase(), (name, value))).collect();
    let mut block = Vec::new();
    for (name, value) in all.into_values() {
        block.extend(name.encode_wide().chain(OsStr::new("=").encode_wide()).chain(value.encode_wide()).chain([0]));
    }
    block.push(0);
    Some(block)
}

/// Waits on a thread of Windows for a process to end.
struct Watch {
    wait: isize,
    /// What Windows calls back with.
    _exit: Arc<Exit>,
    /// Open as long as we watch, so that no other process gets the same id.
    _process: OwnedHandle,
}

struct Exit {
    pid: u32,
    tell: Callback<u32>,
}

impl Watch {
    fn start(process: OwnedHandle, pid: u32, tell: Callback<u32>) -> windows::core::Result<Watch> {
        let exit = Arc::new(Exit { pid, tell });
        let handle = HANDLE(process.as_raw_handle());
        let mut wait = HANDLE::default();
        unsafe {
            let context = Some(Arc::as_ptr(&exit).cast());
            RegisterWaitForSingleObject(&mut wait, handle, Some(ended), context, INFINITE, WT_EXECUTEONLYONCE)
                .inspect_err(|_| {
                    // Nobody would ever hear that it ended, and it has hardly begun.
                    let _ = TerminateProcess(handle, 1);
                })?;
        }
        Ok(Watch { wait: wait.0 as isize, _exit: exit, _process: process })
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // With this handle it returns only when no callback is running any more, so `_exit` can go.
        let _ = unsafe { UnregisterWaitEx(HANDLE(self.wait as *mut c_void), Some(INVALID_HANDLE_VALUE)) };
    }
}

unsafe extern "system" fn ended(exit: *mut c_void, _timed_out: u8) {
    no_panic((), || {
        if let Some(exit) = unsafe { exit.cast::<Exit>().as_ref() } {
            (exit.tell)(exit.pid);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;
    use std::sync::mpsc::{self, Receiver};
    use std::time::Duration;

    fn cmd(folder: &Folder, environment: Vec<(&'static str, String)>) -> Launch {
        let exe = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        Launch { exe, folder: folder.path().into(), environment }
    }

    fn ear() -> (Callback<u32>, Receiver<u32>) {
        let (tx, rx) = mpsc::channel();
        (Arc::new(move |pid| _ = tx.send(pid)), rx)
    }

    #[test]
    fn starts_in_its_folder_with_its_environment() {
        let folder = Folder::new();
        let launch = cmd(&folder, vec![("CC_TEST", "two words ✓".into()), ("windir", "replaced".into())]);
        let (tell, told) = ear();
        let command = "/d /u /c \"(echo %CC_TEST%& echo %WINDIR%& echo %PATHEXT%)> out.txt\"";
        let running = spawn(&launch, command, tell).unwrap();
        assert_eq!(told.recv_timeout(Duration::from_secs(20)), Ok(running.pid()));
        let units: Vec<u16> =
            folder.read("out.txt").unwrap().as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b)).collect();
        let out = String::from_utf16(&units).unwrap();
        let lines: Vec<&str> = out.lines().collect();
        assert_eq!(lines[..2], ["two words ✓", "replaced"]);
        assert!(lines[2].contains(".EXE"), "ours is still there");
        assert!(told.recv_timeout(Duration::from_millis(300)).is_err(), "told only once");
    }

    #[test]
    fn dropping_stops_watching_and_the_game_goes_on() {
        let folder = Folder::new();
        let (tell, told) = ear();
        let command = "/d /c \"ping -n 2 127.0.0.1 >nul & echo done>out.txt\"";
        let running = spawn(&cmd(&folder, vec![]), command, tell).unwrap();
        assert!(!format!("{running:?}").is_empty());
        drop(running);
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while folder.read("out.txt").is_none_or(|text| text.is_empty()) {
            assert!(std::time::Instant::now() < deadline, "it ended with us");
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(told.recv(), Err(mpsc::RecvError), "the callback is gone and was never used");
    }

    #[test]
    fn what_is_not_there_cannot_start() {
        let folder = Folder::new();
        let mut launch = cmd(&folder, vec![("SECRET", "invented-secret".into())]);
        launch.exe = folder.path().join("missing.exe");
        let error = spawn(&launch, "", ear().0).unwrap_err().to_string();
        assert!(error.starts_with("Cannot start the game: ") && !error.contains("invented-secret"), "{error}");
    }

    #[test]
    fn added_values_replace_ours() {
        let ours = [("b", "1"), ("=C:", r"C:\x"), ("A", "1")].map(|(n, v)| (n.into(), v.into()));
        let block = environment(ours.clone().into_iter(), &[("B", "2".into())]).unwrap();
        assert_eq!(String::from_utf16(&block).unwrap(), "=C:=C:\\x\0A=1\0B=2\0\0");
        assert!(environment(ours.into_iter(), &[("B", "2\0C=3".into())]).is_none());
    }

    #[test]
    fn a_running_game_can_go_to_another_thread() {
        fn sendable<T: Send + 'static>() {}
        sendable::<Running>();
    }
}
