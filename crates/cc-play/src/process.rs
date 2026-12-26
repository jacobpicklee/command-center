//! Which programs run, starting one and ending one.

use cc_base::from_wide;
use std::fs;
use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows::Win32::Foundation::{
    E_ACCESSDENIED, ERROR_ACCESS_DENIED, ERROR_NO_MORE_FILES, FILETIME, HANDLE, WAIT_OBJECT_0,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::core::{Owned, PWSTR, Result};

/// Whether any program from `folder` or a folder in it runs.
pub fn runs_in(folder: &Path) -> Result<bool> {
    let mut folders = vec![start_of(&folder.to_string_lossy())];
    // Windows reports where a program really is, also if `folder` is a link.
    folders.extend(fs::canonicalize(folder).map(|real| start_of(&real.to_string_lossy())));
    let mut found = false;
    each(|pid, _, buffer| {
        found = exe_of(pid, buffer).is_some_and(|exe| folders.iter().any(|f| exe.to_uppercase().starts_with(f)));
        !found
    })?;
    Ok(found)
}

/// One process. Windows gives the number of one that ended to another, so the time belongs to it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Id {
    pub pid: u32,
    started: u64,
}

impl Id {
    pub fn started(&self) -> SystemTime {
        // Counted from 1601, in steps of 100 ns.
        let since_1970 = self.started.saturating_sub(116_444_736_000_000_000);
        UNIX_EPOCH + Duration::from_micros(since_1970 / 10)
    }
}

/// The programs of this user session whose file name is `wanted`, with their paths.
pub fn list(wanted: impl Fn(&str) -> bool) -> Result<Vec<(Id, String)>> {
    let session = session_of(std::process::id());
    let mut all = Vec::new();
    each(|pid, name, buffer| {
        if wanted(name)
            && session_of(pid) == session
            && let Some(exe) = exe_of(pid, buffer)
            && let Some(started) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION).and_then(|p| started(&p))
        {
            all.push((Id { pid, started }, exe));
        }
        true
    })?;
    Ok(all)
}

/// Starts a program that goes on without us.
pub fn start(exe: &Path, arguments: &str) -> io::Result<()> {
    let start = |flags| {
        let mut command = Command::new(exe);
        command.raw_arg(arguments).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        command.current_dir(exe.parent().unwrap_or(Path::new(""))).creation_flags(flags).spawn().map(drop)
    };
    // Out of any job we are in, so that it outlives us. Not every job allows that.
    match start(CREATE_BREAKAWAY_FROM_JOB.0) {
        Err(e) if e.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32) => start(0),
        other => other,
    }
}

/// Blocks until it is gone, up to two seconds. One that is gone already is fine.
pub fn end(id: Id) -> Result<()> {
    let rights = PROCESS_TERMINATE | PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION;
    let Some(process) = open(id.pid, rights) else {
        let there = open(id.pid, PROCESS_QUERY_LIMITED_INFORMATION).and_then(|p| started(&p)) == Some(id.started);
        return if there { Err(E_ACCESSDENIED.into()) } else { Ok(()) };
    };
    // One that ended keeps its number for as long as anybody has it open.
    let ended = unsafe { WaitForSingleObject(*process, 0) } == WAIT_OBJECT_0;
    if ended || started(&process) != Some(id.started) {
        return Ok(());
    }
    unsafe {
        TerminateProcess(*process, 1)?;
        WaitForSingleObject(*process, 2000);
    }
    Ok(())
}

fn open(pid: u32, rights: windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS) -> Option<Owned<HANDLE>> {
    unsafe { OpenProcess(rights, false, pid).ok().map(|h| Owned::new(h)) }
}

fn started(process: &Owned<HANDLE>) -> Option<u64> {
    let [mut created, mut a, mut b, mut c] = [FILETIME::default(); 4];
    unsafe { GetProcessTimes(**process, &mut created, &mut a, &mut b, &mut c) }.ok()?;
    Some((u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime))
}

fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(pid, &mut session) }.ok()?;
    Some(session)
}

/// Calls `look` with the number and file name of every process, and room for a path, until it returns false.
fn each(mut look: impl FnMut(u32, &str, &mut [u16]) -> bool) -> Result<()> {
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut buffer = vec![0; 32768];
    unsafe {
        let all = Owned::new(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
        let mut next = Process32FirstW(*all, &mut entry);
        while next.is_ok() {
            if !look(entry.th32ProcessID, &from_wide(&entry.szExeFile), &mut buffer) {
                return Ok(());
            }
            next = Process32NextW(*all, &mut entry);
        }
        match next {
            Err(e) if e.code() != ERROR_NO_MORE_FILES.to_hresult() => Err(e),
            _ => Ok(()),
        }
    }
}

/// What the path of every program in `folder` starts with, in upper case.
pub fn start_of(folder: &str) -> String {
    let plain = match folder.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => folder.strip_prefix(r"\\?\").unwrap_or(folder).to_string(),
    };
    plain.replace('/', r"\").trim_end_matches('\\').to_uppercase() + r"\"
}

/// `None` for the few that Windows keeps to itself, which are no games.
fn exe_of(pid: u32, buffer: &mut [u16]) -> Option<String> {
    let mut length = buffer.len() as u32;
    let process = open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    unsafe {
        QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length).ok()?;
    }
    Some(String::from_utf16_lossy(buffer.get(..length as usize)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn finds_this_test() {
        let exe = std::env::current_exe().unwrap();
        let folder = exe.parent().unwrap();
        assert!(runs_in(folder).unwrap());
        assert!(runs_in(folder.parent().unwrap()).unwrap(), "also further down");
        assert!(runs_in(Path::new(&folder.to_string_lossy().to_lowercase())).unwrap());
        let links = Folder::new();
        links.link("link", folder);
        assert!(runs_in(&links.path().join("link")).unwrap());
    }

    #[test]
    fn ends_only_the_process_that_is_meant() {
        let mut child = Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(Stdio::null()).spawn().unwrap();
        let ours = |(id, _): &(Id, String)| id.pid == child.id();
        let (id, exe) = list(|name| name.eq_ignore_ascii_case("ping.exe")).unwrap().into_iter().find(ours).unwrap();
        assert!(exe.to_uppercase().ends_with(r"\PING.EXE"));
        end(Id { started: id.started + 1, ..id }).unwrap();
        assert!(child.try_wait().unwrap().is_none(), "that was another process");
        end(id).unwrap();
        assert!(child.try_wait().unwrap().is_some());
        end(id).unwrap();
    }

    #[test]
    fn starts_what_goes_on_alone() {
        let folder = Folder::new();
        let exe = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\cmd.exe");
        let out = folder.path().join("out.txt");
        start(&exe, &format!("/d /c \"echo --exec=\"two words\"> \"{}\"\"", out.display())).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while folder.read("out.txt").is_none_or(|text| text.is_empty()) {
            assert!(std::time::Instant::now() < end);
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(folder.read("out.txt").unwrap(), b"--exec=\"two words\"\r\n", "quoted as it was given");
        assert!(start(&folder.path().join("missing.exe"), "").is_err());
    }

    #[test]
    fn nothing_runs_in_an_empty_folder() {
        let folder = Folder::new();
        assert!(!runs_in(folder.path()).unwrap());
        assert!(!runs_in(&folder.path().join("missing")).unwrap());
    }

    #[test]
    fn a_similar_name_is_another_folder() {
        assert_eq!(start_of(r"\\?\C:\Games\One"), r"C:\GAMES\ONE\");
        assert_eq!(start_of("C:/Games/One/"), r"C:\GAMES\ONE\");
        assert_eq!(start_of(r"\\?\UNC\pc\share"), r"\\PC\SHARE\");
        assert!(!r"C:\GAMES\ONE-TEST\A.EXE".starts_with(&start_of(r"C:\Games\One")));
    }
}
