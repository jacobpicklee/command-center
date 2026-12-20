//! Last words of a dying process: give the taskbar back, then end at once. The guard process does the
//! same from outside, so nothing here has to succeed.

use cc_base::{log, no_panic};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use windows::Win32::System::Diagnostics::Debug::{EXCEPTION_POINTERS, SetUnhandledExceptionFilter};
use windows::Win32::System::ErrorReporting::{WER_FAULT_REPORTING, WER_FAULT_REPORTING_NO_UI, WerSetFlags};
use windows::Win32::System::Threading::{
    CreateThread, GetCurrentProcess, Sleep, THREAD_CREATION_FLAGS, TerminateProcess, WaitForSingleObject,
};

/// A crashed process that may hold any lock gets this long to restore before it ends.
const RESTORE_MS: u32 = 3_000;

static CRASHED: AtomicBool = AtomicBool::new(false);
static CODE: AtomicU32 = AtomicU32::new(0);
static ADDRESS: AtomicUsize = AtomicUsize::new(0);

pub fn install() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = info.payload_as_str().unwrap_or("no message");
        // A failed print may have happened inside the log function, which would lock up here.
        if !text.starts_with("failed printing to") {
            log!("panic at {}: {text}", info.location().map(ToString::to_string).unwrap_or_default());
        }
        previous(info);
        // Most panics are caught, or unwind and drop `HiddenTaskbar`. These two abort instead, in a
        // way that skips the exception filter below.
        if text.contains("in a function that cannot unwind") || text.contains("in a destructor during cleanup") {
            restore_on_new_thread();
        }
    }));
    unsafe {
        SetUnhandledExceptionFilter(Some(on_crash));
        // A crash dialog would keep the process alive, and the guard waiting, with the taskbar gone.
        let _ = WerSetFlags(WER_FAULT_REPORTING(WER_FAULT_REPORTING_NO_UI));
    }
}

unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
    // A second crash while the first is handled, perhaps in the restore itself: let that finish or
    // time out.
    if CRASHED.swap(true, Ordering::AcqRel) {
        unsafe { Sleep(RESTORE_MS) };
    }
    let record = unsafe { info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) };
    if let Some(record) = record {
        CODE.store(record.ExceptionCode.0 as u32, Ordering::Release);
        ADDRESS.store(record.ExceptionAddress as usize, Ordering::Release);
    }
    restore_on_new_thread();
    unsafe {
        let _ = TerminateProcess(GetCurrentProcess(), CODE.load(Ordering::Acquire).max(1));
    }
    0
}

/// The crashed thread may be out of stack or stuck with a lock, so it only waits, and not forever.
fn restore_on_new_thread() {
    unsafe {
        if let Ok(thread) = CreateThread(None, 0, Some(restore_thread), None, THREAD_CREATION_FLAGS(0), None) {
            WaitForSingleObject(thread, RESTORE_MS);
        }
    }
}

unsafe extern "system" fn restore_thread(_: *mut c_void) -> u32 {
    no_panic((), || {
        // Never take the taskbar from another running instance.
        let result = crate::guard::give_taskbar_back(std::process::id());
        let (code, address) = (CODE.load(Ordering::Acquire), ADDRESS.load(Ordering::Acquire));
        log!("crashed with {code:#x} at {address:#x}, taskbar: {result:?}");
    });
    0
}
