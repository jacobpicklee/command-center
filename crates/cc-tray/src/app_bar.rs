//! `SHAppBarMessage` calls of our own process, such as our bars reserving their space.
//!
//! shell32 hands the tray window an `APPBARDATA` to read and to answer in. Within one process that is a plain
//! pointer, which means nothing to Explorer, so it gets a copy in shared memory instead.
//! Never pass the pointer on as if it were Explorer's: it would read that address, and crash.

use crate::explorer::Explorer;
use crate::message::{APP_BAR, AppBarCall, app_bar_call};
use crate::owner::{hwnd, pid_of};
use std::ffi::c_void;
use windows::Win32::Foundation::{HANDLE, LPARAM, WPARAM};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::UI::Shell::{SHAllocShared, SHFreeShared, SHLockShared, SHUnlockShared};
use windows::Win32::UI::WindowsAndMessaging::WM_COPYDATA;

/// Size of the `APPBARDATA` in a call, which has the same layout for every program.
const DATA: usize = 40;

/// The answer to the call. `None` if it is not from this process and can go to Explorer as it is.
pub fn own_call(explorer: &Explorer, w: WPARAM, bytes: &[u8]) -> Option<isize> {
    let call = app_bar_call(bytes)?;
    // Handles fit in 32 bits. The window alone does not tell, as a question needs none.
    let ours = call.memory > u64::from(u32::MAX) || pid_of(hwnd(call.hwnd)) == std::process::id();
    (ours && call.memory != 0).then(|| ask(explorer, w, &call).unwrap_or(0))
}

/// `None` if something is missing. shell32 then reports a failure to the caller.
fn ask(explorer: &Explorer, w: WPARAM, call: &AppBarCall) -> Option<isize> {
    let to = explorer.window().map(pid_of)?;
    let ours = Locked::new(HANDLE(call.memory as *mut c_void), std::process::id())?;
    let copy = Shared::new(&ours, to)?;
    let mut message = call.with_memory(copy.handle.0 as u64, to);
    let data = COPYDATASTRUCT { dwData: APP_BAR, cbData: message.len() as u32, lpData: message.as_mut_ptr().cast() };
    let answer = explorer.send(WM_COPYDATA, w, LPARAM(&raw const data as isize))?;
    let theirs = Locked::new(copy.handle, to)?;
    unsafe { std::ptr::copy_nonoverlapping(theirs.0.cast::<u8>(), ours.0.cast::<u8>(), DATA) };
    Some(answer)
}

struct Locked(*mut c_void);

impl Locked {
    fn new(handle: HANDLE, pid: u32) -> Option<Locked> {
        let at = unsafe { SHLockShared(handle, pid) };
        (!at.is_null()).then_some(Locked(at))
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        let _ = unsafe { SHUnlockShared(self.0) };
    }
}

/// A copy of an `APPBARDATA` that the process `pid` can open.
struct Shared {
    handle: HANDLE,
    pid: u32,
}

impl Shared {
    fn new(data: &Locked, pid: u32) -> Option<Shared> {
        // For another process this is a handle of that process. Should Windows ever answer with a pointer, as it
        // does for our own, it must not get out.
        let handle = unsafe { SHAllocShared(Some(data.0), DATA as u32, pid) };
        (!handle.is_invalid() && handle.0 as usize <= u32::MAX as usize).then_some(Shared { handle, pid })
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        let _ = unsafe { SHFreeShared(self.handle, self.pid) };
    }
}
