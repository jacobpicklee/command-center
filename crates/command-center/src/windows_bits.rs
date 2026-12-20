//! The few Windows calls the program itself needs.

use cc_base::{log, wide};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::ProcessStatus::{
    GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess};
use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
use windows::core::w;

/// Memory only this process uses: the number the project is judged by.
pub fn private_memory_mb() -> f32 {
    let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
    let size = size_of_val(&m) as u32;
    let counters = (&raw mut m).cast::<PROCESS_MEMORY_COUNTERS>();
    let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), counters, size) };
    m.PrivateUsage as f32 / (1024.0 * 1024.0)
}

/// Held for the life of the program. `None` if it is already running.
pub fn only_instance() -> Option<HANDLE> {
    unsafe {
        let mutex = CreateMutexW(None, false, w!("command-center-running")).ok()?;
        (GetLastError() != ERROR_ALREADY_EXISTS).then_some(mutex)
    }
}

/// Asks a running copy to quit the normal way.
pub fn ask_to_quit() -> bool {
    unsafe {
        let main = FindWindowW(w!("CommandCenterMain"), None).unwrap_or(HWND::default());
        !main.is_invalid() && PostMessageW(Some(main), WM_CLOSE, WPARAM(0), LPARAM(0)).is_ok()
    }
}

/// Adds or removes our entry among the programs Windows starts at login.
pub fn set_autostart(on: bool) {
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
    let name = w!("command-center");
    let Ok(exe) = std::env::current_exe() else { return };
    let command = wide(&format!("\"{}\"", exe.display()));
    let result = unsafe {
        if on {
            let bytes = (command.len() * 2) as u32;
            RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(command.as_ptr().cast()), bytes)
        } else {
            RegDeleteKeyValueW(HKEY_CURRENT_USER, key, name)
        }
    };
    if on && result.is_err() {
        log!("autostart not saved: {}", windows::core::Error::from_hresult(result.to_hresult()));
    }
}
