//! The processes that may be ended: the user's own, in this session, none that Windows needs.

use std::path::PathBuf;
use windows::Win32::Foundation::{CloseHandle, E_ACCESSDENIED, FILETIME, HANDLE};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{
    K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, IsProcessCritical, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess,
};
use windows::core::{BOOL, HSTRING, PWSTR, Result};

/// Windows marks only some of what it cannot do without as critical.
const NEEDED: [&str; 16] = [
    "system",
    "registry",
    "memory compression",
    "smss.exe",
    "csrss.exe",
    "wininit.exe",
    "winlogon.exe",
    "services.exe",
    "lsass.exe",
    "lsaiso.exe",
    "svchost.exe",
    "fontdrvhost.exe",
    "dwm.exe",
    "sihost.exe",
    "conhost.exe",
    "explorer.exe",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    /// The exe's file name.
    pub name: String,
    pub path: PathBuf,
    /// Private bytes.
    pub memory: u64,
    /// When it started, which tells it from a later process with the same id.
    pub started: u64,
}

struct Process(HANDLE);

impl Process {
    fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<Process> {
        unsafe { OpenProcess(access, false, pid) }.map(Process)
    }

    fn path(&self) -> Option<PathBuf> {
        let mut buffer = [0u16; 1024];
        let mut length = buffer.len() as u32;
        let out = PWSTR(buffer.as_mut_ptr());
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, out, &mut length) }.ok()?;
        Some(String::from_utf16_lossy(buffer.get(..length as usize)?).into())
    }

    fn started(&self) -> Option<u64> {
        let (mut created, mut a, mut b, mut c) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        unsafe { GetProcessTimes(self.0, &mut created, &mut a, &mut b, &mut c) }.ok()?;
        Some((created.dwHighDateTime as u64) << 32 | created.dwLowDateTime as u64)
    }

    fn memory(&self) -> u64 {
        let mut counters = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
        let out = (&raw mut counters).cast::<PROCESS_MEMORY_COUNTERS>();
        match unsafe { K32GetProcessMemoryInfo(self.0, out, size) }.as_bool() {
            true => counters.PrivateUsage as u64,
            false => 0,
        }
    }

    fn critical(&self) -> bool {
        let mut critical = BOOL(0);
        // Not knowing counts as critical.
        unsafe { IsProcessCritical(self.0, &mut critical) }.is_err() || critical.as_bool()
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn session(pid: u32) -> Option<u32> {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(pid, &mut session) }.ok()?;
    Some(session)
}

/// Left out whatever else is true: what Windows needs, and every copy of this program.
fn kept_out(name: &str, own_name: &str) -> bool {
    NEEDED.iter().any(|n| name.eq_ignore_ascii_case(n)) || name.eq_ignore_ascii_case(own_name)
}

fn file_name(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Takes a few milliseconds, so call it from a worker.
pub fn list() -> Vec<Proc> {
    let own = unsafe { GetCurrentProcessId() };
    let own_name = std::env::current_exe().map(|p| file_name(&p)).unwrap_or_default();
    let here = session(own);
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else { return Vec::new() };
    let snapshot = Process(snapshot);
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut found = Vec::new();
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) }.is_ok();
    while more {
        let pid = entry.th32ProcessID;
        let name = cc_base::from_wide(&entry.szExeFile);
        if pid != own && !kept_out(&name, &own_name) && session(pid) == here {
            found.extend(describe(pid, name));
        }
        more = unsafe { Process32NextW(snapshot.0, &mut entry) }.is_ok();
    }
    found
}

fn describe(pid: u32, name: String) -> Option<Proc> {
    // What cannot even be asked about cannot be ended either.
    let process = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
    if process.critical() {
        return None;
    }
    Some(Proc { pid, name, path: process.path()?, memory: process.memory(), started: process.started()? })
}

/// Ends the process that was listed, and only that one.
pub fn end(listed: &Proc) -> Result<()> {
    let process = Process::open(listed.pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)?;
    if process.started() != Some(listed.started) || process.critical() {
        return Err(E_ACCESSDENIED.into());
    }
    unsafe { TerminateProcess(process.0, 1) }
}

/// What a program calls itself, as in Task Manager. Reads the file.
pub fn description(exe: &std::path::Path) -> Option<String> {
    let exe = HSTRING::from(exe);
    let size = unsafe { GetFileVersionInfoSizeW(&exe, None) };
    if size == 0 {
        return None;
    }
    let mut info = vec![0u8; size as usize];
    unsafe { GetFileVersionInfoW(&exe, None, size, info.as_mut_ptr().cast()) }.ok()?;
    let query = |what: &str| {
        let (mut value, mut length) = (std::ptr::null_mut(), 0);
        let what = HSTRING::from(what);
        let found = unsafe { VerQueryValueW(info.as_ptr().cast(), &what, &mut value, &mut length) }.as_bool();
        (found && !value.is_null()).then_some((value.cast::<u16>().cast_const(), length as usize))
    };
    // This length is in bytes, that of a text in characters.
    let (languages, bytes) = query(r"\VarFileInfo\Translation")?;
    if bytes < 4 {
        return None;
    }
    // SAFETY: Windows points into `info`, where it has found that much.
    let (language, page) = unsafe { (languages.read_unaligned(), languages.add(1).read_unaligned()) };
    let (text, length) = query(&format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription"))?;
    // SAFETY: as above.
    let text: Vec<u16> = (0..length).map(|i| unsafe { text.add(i).read_unaligned() }).collect();
    Some(cc_base::from_wide(&text).trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    #[test]
    fn lists_no_windows_processes_and_not_ourselves() {
        let started = Instant::now();
        let all = list();
        println!("{} processes in {:?}", all.len(), started.elapsed());
        assert!(all.iter().all(|p| p.pid != std::process::id() && p.pid > 4));
        for name in NEEDED {
            assert!(all.iter().all(|p| !p.name.eq_ignore_ascii_case(name)), "{name}");
        }
        assert!(kept_out("LSASS.EXE", "x.exe") && kept_out("Command-Center.exe", "command-center.exe"));
    }

    #[test]
    fn programs_say_what_they_are_called() {
        let notepad = PathBuf::from(std::env::var("SystemRoot").unwrap()).join(r"System32\notepad.exe");
        // The text depends on the language of Windows.
        assert!(description(&notepad).is_some_and(|d| d.len() > 2));
        assert_eq!(description(r"C:\no such program.exe".as_ref()), None);
        assert_eq!(description(&std::env::current_exe().unwrap()), None, "a test has no description");
    }

    /// Only ever ends a process this test started.
    #[test]
    fn ends_the_process_that_was_listed_and_no_other() {
        let mut child = Command::new("ping.exe")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .unwrap();
        let listed = list().into_iter().find(|p| p.pid == child.id()).expect("our child is listed");
        assert!(listed.name.eq_ignore_ascii_case("ping.exe") && listed.memory > 0, "{listed:?}");

        let reused = Proc { started: listed.started + 1, ..listed.clone() };
        assert!(end(&reused).is_err(), "same id, another process");
        assert!(child.try_wait().unwrap().is_none(), "still running");

        end(&listed).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while child.try_wait().unwrap().is_none() {
            assert!(Instant::now() < deadline, "it did not end");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}
