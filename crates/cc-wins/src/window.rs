//! Reading one window. Nothing here sends a message to the window, so a hung app cannot block it.

use std::ffi::c_void;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use cc_base::from_wide;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GA_ROOT, GW_OWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW, GetPropW, GetWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, InternalGetWindowText, IsWindowVisible,
};
use windows::core::{PCSTR, PCWSTR, PWSTR, s, w};

pub const FRAME_CLASS: &str = "ApplicationFrameWindow";
const CORE_CLASS: PCWSTR = w!("Windows.UI.Core.CoreWindow");

pub fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

pub fn pid(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

pub fn class_name(h: HWND) -> String {
    let mut buf = [0u16; 256];
    unsafe { GetClassNameW(h, &mut buf) };
    from_wide(&buf)
}

/// The caption Windows holds for the window; `GetWindowTextW` may instead send `WM_GETTEXT`.
pub fn title(h: HWND) -> String {
    let mut buf = [0u16; 512];
    unsafe { InternalGetWindowText(h, &mut buf) };
    from_wide(&buf)
}

pub fn ex_style(h: HWND) -> u32 {
    unsafe { GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 }
}

pub fn owner(h: HWND) -> Option<HWND> {
    unsafe { GetWindow(h, GW_OWNER) }.ok().filter(|o| !o.is_invalid())
}

pub fn is_top_level(h: HWND) -> bool {
    unsafe { GetAncestor(h, GA_ROOT) == h }
}

pub fn is_visible(h: HWND) -> bool {
    unsafe { IsWindowVisible(h).as_bool() }
}

pub fn is_cloaked(h: HWND) -> bool {
    let mut cloaked = 0u32;
    let got = unsafe { DwmGetWindowAttribute(h, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4) };
    got.is_ok() && cloaked != 0
}

pub fn is_deleted_from_taskbar(h: HWND) -> bool {
    !unsafe { GetPropW(h, w!("ITaskList_Deleted")) }.0.is_null()
}

pub fn file_name(path: &std::path::Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Windows draws a stand-in ("ghost") over a window that stopped responding. The ghost is alive:
/// it is what has the focus, and it can be minimized and restored for the hung app.
type GhostLookup = unsafe extern "system" fn(HWND) -> HWND;

/// Undocumented user32 exports, there since Vista. Absent, hung windows are treated like others.
fn ghost_lookup(name: PCSTR, cache: &OnceLock<Option<GhostLookup>>, h: HWND) -> Option<HWND> {
    let lookup = (*cache.get_or_init(|| unsafe {
        let user32 = GetModuleHandleW(w!("user32.dll")).ok()?;
        // SAFETY: both exports take and return a window handle.
        GetProcAddress(user32, name)
            .map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, GhostLookup>(f))
    }))?;
    let other = unsafe { lookup(h) };
    (!other.is_invalid()).then_some(other)
}

/// The stand-in for `h`, if it is hung.
pub fn ghost_of(h: HWND) -> Option<HWND> {
    static CACHE: OnceLock<Option<GhostLookup>> = OnceLock::new();
    ghost_lookup(s!("GhostWindowFromHungWindow"), &CACHE, h)
}

/// The window `h` stands in for, or `h` itself.
pub fn behind_ghost(h: HWND) -> HWND {
    static CACHE: OnceLock<Option<GhostLookup>> = OnceLock::new();
    ghost_lookup(s!("HungWindowFromGhostWindow"), &CACHE, h).unwrap_or(h)
}

/// A process opened with the one right that also works on elevated processes.
struct Process(HANDLE);

impl Process {
    fn open(pid: u32) -> Option<Process> {
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok().map(Process)
    }

    fn path(&self) -> Option<PathBuf> {
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let name = PWSTR(buf.as_mut_ptr());
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, name, &mut len) }.ok()?;
        let path = buf.get(..len as usize)?;
        Some(std::ffi::OsString::from_wide(path).into())
    }

    /// Only packaged processes have one.
    fn aumid(&self) -> Option<String> {
        let mut buf = [0u16; 256];
        let mut len = buf.len() as u32;
        let err = unsafe { GetApplicationUserModelId(self.0, &mut len, Some(PWSTR(buf.as_mut_ptr()))) };
        (err.0 == 0).then(|| from_wide(&buf)).filter(|s| !s.is_empty())
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn window_aumid(h: HWND) -> Option<String> {
    let store: IPropertyStore = unsafe { SHGetPropertyStoreForWindow(h) }.ok()?;
    let value = unsafe { store.GetValue(&PKEY_AppUserModel_ID) }.ok()?;
    (value.vt() == VT_LPWSTR).then(|| value.to_string()).filter(|s| !s.is_empty())
}

/// Which app a window belongs to. Read once per window.
pub struct Identity {
    pub exe: PathBuf,
    pub aumid: Option<String>,
    /// False for a Store app frame whose app process is not found yet: read again later.
    pub complete: bool,
}

pub fn identity(h: HWND, class: &str, pid: u32) -> Identity {
    let aumid = window_aumid(h);
    if class == FRAME_CLASS {
        // The frame belongs to ApplicationFrameHost.exe; the app is in a CoreWindow of another process.
        let app = app_process(h, pid, aumid.as_deref());
        let aumid = aumid.or_else(|| app.as_ref().and_then(Process::aumid));
        let exe = app.as_ref().and_then(Process::path);
        let complete = exe.is_some() && aumid.is_some();
        return Identity { exe: exe.unwrap_or_default(), aumid, complete };
    }
    let process = Process::open(pid);
    let exe = process.as_ref().and_then(Process::path).unwrap_or_default();
    let aumid = aumid.or_else(|| process.as_ref().and_then(Process::aumid));
    Identity { exe, aumid, complete: true }
}

fn app_process(frame: HWND, frame_pid: u32, aumid: Option<&str>) -> Option<Process> {
    // While the app runs, its CoreWindow is a child of the frame.
    if let Ok(core) = unsafe { FindWindowExW(Some(frame), None, CORE_CLASS, None) } {
        let p = pid(core);
        if p != 0 && p != frame_pid {
            return Process::open(p);
        }
    }
    // Minimized or suspended, it is a top-level window: match it by AUMID.
    let aumid = aumid?;
    let mut after = None;
    for _ in 0..64 {
        let core = unsafe { FindWindowExW(None, after, CORE_CLASS, None) }.ok()?;
        if let Some(process) = Process::open(pid(core))
            && process.aumid().as_deref() == Some(aumid)
        {
            return Some(process);
        }
        after = Some(core);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_own_process() {
        let me = Process::open(std::process::id()).unwrap();
        assert_eq!(me.path().unwrap(), std::env::current_exe().unwrap());
        assert_eq!(me.aumid(), None, "a test binary is not packaged");
        assert!(Process::open(0).is_none());
    }

    #[test]
    fn dead_window_reads_as_nothing() {
        let h = hwnd(0x7fff_fff0);
        assert_eq!((pid(h), title(h), class_name(h)), (0, String::new(), String::new()));
        assert!(!is_visible(h) && !is_cloaked(h) && owner(h).is_none() && window_aumid(h).is_none());
    }
}
