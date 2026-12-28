//! Lock, sleep, restart, shut down, sign out, screens off and emptying the recycle bin. None of these block the caller.
//! Restart, shut down and sign out leave apps their chance to ask about unsaved work.

use std::thread;

use cc_base::{log, no_panic};
use windows::Win32::Foundation::{
    CloseHandle, E_UNEXPECTED, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LPARAM, LUID, WPARAM,
};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::RemoteDesktop::{
    WTS_CURRENT_SESSION, WTSFreeMemory, WTSINFOEXW, WTSQuerySessionInformationW, WTSSessionInfoEx,
};
use windows::Win32::System::Shutdown::{
    EWX_HYBRID_SHUTDOWN, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS, ExitWindowsEx,
    LockWorkStation, SHTDN_REASON_FLAG_PLANNED,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, HWND_MESSAGE, SC_MONITORPOWER, WINDOW_EX_STYLE, WINDOW_STYLE,
    WM_SYSCOMMAND,
};
use windows::core::{Error, PCWSTR, PWSTR, Result, w};

pub fn lock() -> Result<()> {
    unsafe { LockWorkStation() }
}

/// `None` if Windows does not say.
pub fn is_locked() -> Option<bool> {
    // The documentation has only the numbers.
    const LOCKED: i32 = 0;
    const UNLOCKED: i32 = 1;
    let (mut data, mut size) = (PWSTR::null(), 0);
    unsafe { WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut data, &mut size) }.ok()?;
    let info = data.0.cast::<WTSINFOEXW>();
    let flags = (!info.is_null() && size as usize >= size_of::<WTSINFOEXW>())
        // SAFETY: Windows has just filled that many bytes. Level 1 is the only one there is.
        .then(|| unsafe { info.read_unaligned() })
        .filter(|info| info.Level == 1)
        .map(|info| unsafe { info.Data.WTSInfoExLevel1.SessionFlags });
    unsafe { WTSFreeMemory(data.0.cast()) };
    match flags {
        Some(LOCKED) => Some(true),
        Some(UNLOCKED) => Some(false),
        _ => None,
    }
}

/// Until somebody touches the mouse or the keyboard.
pub fn screens_off() -> Result<()> {
    // Windows does it when any window passes this command on, and may take its time.
    on_thread("cc-screens", || unsafe {
        const OFF: isize = 2;
        let (class, name) = (w!("STATIC"), PCWSTR::null());
        let (ex, style, parent) = (WINDOW_EX_STYLE(0), WINDOW_STYLE(0), Some(HWND_MESSAGE));
        match CreateWindowExW(ex, class, name, style, 0, 0, 0, 0, parent, None, None, None) {
            Ok(window) => {
                DefWindowProcW(window, WM_SYSCOMMAND, WPARAM(SC_MONITORPOWER as usize), LPARAM(OFF));
                let _ = DestroyWindow(window);
            }
            Err(e) => log!("cannot turn the screens off: {e}"),
        }
    })
}

pub fn sleep() -> Result<()> {
    allow_shutdown()?;
    // The call returns only after the PC wakes again.
    on_thread("cc-sleep", || {
        if unsafe { SetSuspendState(0, 0, 0) } == 0 {
            log!("cannot sleep: {}", Error::from_thread());
        }
    })
}

pub fn restart() -> Result<()> {
    exit(EWX_REBOOT)
}

pub fn shut_down() -> Result<()> {
    // Hybrid is what the Start menu does when fast startup is on.
    exit(EWX_SHUTDOWN | EWX_POWEROFF | EWX_HYBRID_SHUTDOWN)
}

pub fn sign_out() -> Result<()> {
    unsafe { ExitWindowsEx(EWX_LOGOFF, SHTDN_REASON_FLAG_PLANNED) }
}

/// Windows asks the user to confirm.
pub fn empty_recycle_bin() -> Result<()> {
    on_thread("cc-recycle-bin", || unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        // An already empty bin answers E_UNEXPECTED.
        if let Err(e) = SHEmptyRecycleBinW(None, PCWSTR::null(), 0)
            && e.code() != E_UNEXPECTED
        {
            log!("cannot empty the recycle bin: {e}");
        }
        if com.is_ok() {
            CoUninitialize();
        }
    })
}

fn on_thread(name: &str, work: impl FnOnce() + Send + 'static) -> Result<()> {
    thread::Builder::new().name(name.into()).spawn(move || no_panic((), work))?;
    Ok(())
}

fn exit(flags: EXIT_WINDOWS_FLAGS) -> Result<()> {
    allow_shutdown()?;
    unsafe { ExitWindowsEx(flags, SHTDN_REASON_FLAG_PLANNED) }
}

/// Every user holds the shutdown privilege, but it starts out switched off.
fn allow_shutdown() -> Result<()> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut token) }?;
    let result = enable(token);
    let _ = unsafe { CloseHandle(token) };
    result
}

fn enable(token: HANDLE) -> Result<()> {
    let mut luid = LUID::default();
    unsafe { LookupPrivilegeValueW(PCWSTR::null(), SE_SHUTDOWN_NAME, &mut luid) }?;
    let privileges = TOKEN_PRIVILEGES {
        PrivilegeCount: 1,
        Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }],
    };
    unsafe { AdjustTokenPrivileges(token, false, Some(&privileges), 0, None, None) }?;
    // Success can still mean the privilege was not granted.
    match unsafe { GetLastError() } {
        ERROR_NOT_ALL_ASSIGNED => Err(ERROR_NOT_ALL_ASSIGNED.into()),
        _ => Ok(()),
    }
}
