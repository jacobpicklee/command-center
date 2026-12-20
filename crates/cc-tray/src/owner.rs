//! Which program a window belongs to, and noticing when that program ends.

use crate::icons::{Icon, Owner};
use cc_base::from_wide;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
use windows::core::PWSTR;

/// Window handles are 32 bits wide in messages, sign-extended to pointer size.
pub fn hwnd(h: u32) -> HWND {
    HWND(h as i32 as isize as *mut _)
}

/// Windows reuses handles, so the window must still belong to the same program.
pub fn alive(icon: &Icon) -> bool {
    icon.owner.pid != 0 && pid_of(hwnd(icon.hwnd)) == icon.owner.pid
}

pub fn pid_of(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

pub fn of(h: u32) -> Owner {
    let pid = pid_of(hwnd(h));
    Owner { pid, exe: exe_name(pid).unwrap_or_default() }
}

/// File name in lower case. Works for elevated programs too.
pub fn exe_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    let path = path_of(pid).or_else(|| name_from_snapshot(pid))?;
    Some(path.rsplit('\\').next()?.to_lowercase())
}

fn path_of(pid: u32) -> Option<String> {
    let process = Process::open(pid, PROCESS_QUERY_LIMITED_INFORMATION)?;
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    unsafe { QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }.ok()?;
    Some(from_wide(&buf))
}

/// The process list needs no access to the process itself.
fn name_from_snapshot(pid: u32) -> Option<String> {
    let snapshot = Process(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?);
    let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    let mut more = unsafe { Process32FirstW(snapshot.0, &mut entry) };
    while more.is_ok() {
        if entry.th32ProcessID == pid {
            return Some(from_wide(&entry.szExeFile));
        }
        more = unsafe { Process32NextW(snapshot.0, &mut entry) };
    }
    None
}

struct Process(HANDLE);

impl Process {
    fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Option<Process> {
        unsafe { OpenProcess(access, false, pid) }.ok().map(Process)
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// `MAXIMUM_WAIT_OBJECTS`, less one for the message queue.
const MAX_WAIT: usize = 63;

/// Handles of the programs that own icons, to wait on. Windows limits one wait to 63 of them; icons of any
/// program beyond that go away at the next message instead of at once.
#[derive(Default)]
pub struct Watched {
    pids: Vec<u32>,
    processes: Vec<Process>,
}

impl Watched {
    pub fn update(&mut self, wanted: &[u32]) {
        for at in (0..self.pids.len()).rev() {
            if !wanted.contains(&self.pids[at]) {
                self.take(at);
            }
        }
        for &pid in wanted {
            if self.processes.len() >= MAX_WAIT {
                break;
            }
            if !self.pids.contains(&pid)
                && let Some(process) = Process::open(pid, PROCESS_SYNCHRONIZE)
            {
                self.pids.push(pid);
                self.processes.push(process);
            }
        }
    }

    /// Stops watching the program at this position in `handles` and returns its id.
    pub fn take(&mut self, at: usize) -> Option<u32> {
        if at >= self.pids.len() {
            return None;
        }
        self.processes.remove(at);
        Some(self.pids.remove(at))
    }

    pub fn handles(&self) -> Vec<HANDLE> {
        self.processes.iter().map(|p| p.0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_our_own_process() {
        let name = exe_name(std::process::id()).unwrap();
        assert!(name.starts_with("cc_tray") && name.ends_with(".exe"), "{name}");
        assert_eq!(name_from_snapshot(std::process::id()).unwrap().to_lowercase(), name);
    }

    #[test]
    fn no_process_no_name() {
        assert_eq!(exe_name(0), None);
        assert_eq!(of(0xFFFF_FFF0), Owner::default());
    }

    #[test]
    fn watches_each_process_once() {
        let mut watched = Watched::default();
        let me = std::process::id();
        watched.update(&[me, me, 0]);
        assert_eq!(watched.handles().len(), 1);
        watched.update(&[]);
        assert!(watched.handles().is_empty());
    }
}
