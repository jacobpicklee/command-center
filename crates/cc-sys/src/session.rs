//! Lock, sleep, restart, shut down, sign out and emptying the recycle bin. None of these block the caller.
//! Restart, shut down and sign out leave apps their chance to ask about unsaved work.

use std::thread;

use cc_base::{log, no_panic};
use windows::Win32::Foundation::{CloseHandle, E_UNEXPECTED, ERROR_NOT_ALL_ASSIGNED, GetLastError, HANDLE, LUID};
use windows::Win32::Security::{
    AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, SE_SHUTDOWN_NAME,
    TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Power::SetSuspendState;
use windows::Win32::System::Shutdown::{
    EWX_HYBRID_SHUTDOWN, EWX_LOGOFF, EWX_POWEROFF, EWX_REBOOT, EWX_SHUTDOWN, EXIT_WINDOWS_FLAGS, ExitWindowsEx,
    LockWorkStation, SHTDN_REASON_FLAG_PLANNED,
};
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
use windows::core::{Error, PCWSTR, Result};

pub fn lock() -> Result<()> {
    unsafe { LockWorkStation() }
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
