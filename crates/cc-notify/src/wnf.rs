//! Windows Notification Facility: undocumented state changes. Both functions are looked up at run time, so the
//! program still starts if a Windows update removes them.

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows::core::{s, w};

/// How many toasts the notification center holds.
pub const NOTIFICATION_TOTAL: u64 = 0x0D83_063E_A3B8_D035;
pub const QUIET_HOURS_PROFILE: u64 = 0x0D83_063E_A3BF_1C75;

type Handler = Arc<dyn Fn() + Send + Sync>;
type RawCallback = unsafe extern "system" fn(u64, u32, *const c_void, *const c_void, *const c_void, u32) -> i32;
type Subscribe =
    unsafe extern "system" fn(*mut *mut c_void, u64, u32, RawCallback, *const c_void, *const c_void, u32, u32) -> i32;
type Unsubscribe = unsafe extern "system" fn(*mut c_void) -> i32;

/// Unsubscribing may not wait for a callback that is already running. Windows therefore gets a number instead of
/// a pointer, and a late callback finds nothing here.
static HANDLERS: Mutex<Vec<(usize, Handler)>> = Mutex::new(Vec::new());
static NEXT_KEY: AtomicUsize = AtomicUsize::new(1);

pub struct Subscription {
    raw: usize,
    key: usize,
    unsubscribe: Unsubscribe,
}

/// Calls `handler` on a Windows thread for every change, and once right away if the state has a value.
pub fn subscribe(state: u64, handler: impl Fn() + Send + Sync + 'static) -> Option<Subscription> {
    let (subscribe, unsubscribe) = functions()?;
    let key = NEXT_KEY.fetch_add(1, Ordering::Relaxed);
    handlers().push((key, Arc::new(handler)));
    let mut raw = std::ptr::null_mut();
    let status = unsafe { subscribe(&mut raw, state, 0, on_change, key as *const c_void, std::ptr::null(), 0, 0) };
    if status != 0 {
        forget(key);
        cc_base::log!("WNF subscription to {state:#x} failed: {status:#x}");
        return None;
    }
    Some(Subscription { raw: raw as usize, key, unsubscribe })
}

impl Drop for Subscription {
    fn drop(&mut self) {
        unsafe { (self.unsubscribe)(self.raw as *mut c_void) };
        forget(self.key);
    }
}

fn functions() -> Option<(Subscribe, Unsubscribe)> {
    unsafe {
        let ntdll = GetModuleHandleW(w!("ntdll.dll")).ok()?;
        let subscribe = GetProcAddress(ntdll, s!("RtlSubscribeWnfStateChangeNotification"))?;
        let unsubscribe = GetProcAddress(ntdll, s!("RtlUnsubscribeWnfStateChangeNotification"))?;
        Some((
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Subscribe>(subscribe),
            std::mem::transmute::<unsafe extern "system" fn() -> isize, Unsubscribe>(unsubscribe),
        ))
    }
}

unsafe extern "system" fn on_change(
    _state: u64,
    _stamp: u32,
    _type_id: *const c_void,
    key: *const c_void,
    _data: *const c_void,
    _size: u32,
) -> i32 {
    cc_base::no_panic((), || {
        let handler = handlers().iter().find(|(k, _)| *k == key as usize).map(|(_, h)| h.clone());
        if let Some(handler) = handler {
            handler();
        }
    });
    0
}

fn forget(key: usize) {
    let mut handlers = handlers();
    let removed = handlers.iter().position(|(k, _)| *k == key).map(|i| handlers.swap_remove(i));
    drop(handlers);
    // What it captured may run code of its own when freed, so not under the lock.
    drop(removed);
}

fn handlers() -> MutexGuard<'static, Vec<(usize, Handler)>> {
    HANDLERS.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_callback_is_ignored() {
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        handlers().push((usize::MAX, Arc::new(move || _ = counter.fetch_add(1, Ordering::SeqCst))));
        let fire = || unsafe {
            on_change(0, 0, std::ptr::null(), usize::MAX as *const c_void, std::ptr::null(), 0);
        };
        fire();
        forget(usize::MAX);
        fire();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(Arc::strong_count(&calls), 1, "captures are freed");
    }
}
