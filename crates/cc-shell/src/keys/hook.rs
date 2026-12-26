//! The thread that owns the keyboard hook. If it ends for any reason, Windows drops its hooks and every
//! key works as usual, because nothing we swallow ever needs a later event from us.

use super::machine::{Claimed, Event, Held, State};
use super::{Combo, send};
use cc_base::{log, no_panic};
use std::cell::Cell;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST, WaitForSingleObject,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, HC_ACTION, HHOOK, IsHungAppWindow, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_UP, MSG,
    PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP,
    WM_MOUSEMOVE, WM_QUIT,
};
use windows::core::{Error, Owned, Result};

/// `wParam` is the combo.
const FIRE: u32 = WM_APP;
/// A Win tap began or ended, so the mouse hook has to come or go.
const TAP: u32 = WM_APP + 1;

/// Time for a new hook, see [`Hook::renew`].
const RENEW: u32 = WM_APP + 2;

static CLAIMED: AtomicU8 = AtomicU8::new(0);
/// The window of the thread that answers the combos, if it is known.
static UI: AtomicIsize = AtomicIsize::new(0);

thread_local! {
    static STATE: Cell<State> = const { Cell::new(State::new()) };
}

pub fn set_claimed(claimed: Claimed) {
    CLAIMED.store(claimed.0, Ordering::Release);
}

/// While this window hangs, Windows gets its combos back.
pub fn set_ui(hwnd: HWND) {
    UI.store(hwnd.0 as isize, Ordering::Release);
}

fn ui_hangs() -> bool {
    let hwnd = UI.load(Ordering::Acquire);
    // Only looks at what Windows already noted, so it does not wait.
    hwnd != 0 && unsafe { IsHungAppWindow(HWND(hwnd as _)) }.as_bool()
}

/// The running hook. Dropping it removes the hook.
pub struct Hook {
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Hook {
    /// `fire` runs on the hook thread, outside the hook itself.
    pub fn start(fire: fn(Combo)) -> Result<Hook> {
        let (tell, ready) = mpsc::sync_channel(1);
        let thread = thread::Builder::new().name("win-key".into()).stack_size(256 * 1024).spawn(move || {
            no_panic((), || run(fire, tell));
        })?;
        let thread_id = ready.recv().unwrap_or_else(|_| Err(Error::empty()))?;
        Ok(Hook { thread_id, thread: Some(thread) })
    }

    /// Windows takes away a hook that once answered too slowly, and tells nobody. Sleep is the usual time
    /// for that, so this puts in a new one.
    pub fn renew(&self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, RENEW, WPARAM(0), LPARAM(0));
        }
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, WM_QUIT, WPARAM(0), LPARAM(0));
            // Not forever: a callback could be waiting for the very thread that is dropping us.
            if let Some(thread) = &self.thread
                && GetCurrentThreadId() != self.thread_id
            {
                WaitForSingleObject(HANDLE(thread.as_raw_handle()), 1_000);
            }
        }
    }
}

fn run(fire: fn(Combo), tell: mpsc::SyncSender<Result<u32>>) {
    let mut message = MSG::default();
    let hook = unsafe {
        // Windows silently removes a hook that answers too slowly, so do not wait behind other work.
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE); // creates the message queue
        SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).map(|h| Owned::new(h))
    };
    let mut hook = match hook {
        Ok(hook) => {
            let _ = tell.send(Ok(unsafe { GetCurrentThreadId() }));
            hook
        }
        Err(e) => return drop(tell.send(Err(e))),
    };
    let mut mouse: Option<Owned<HHOOK>> = None;
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.0 > 0 {
        match message.message {
            FIRE => {
                if let Some(combo) = Combo::from_index(message.wParam.0) {
                    no_panic((), || fire(combo));
                }
            }
            RENEW => match unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) } {
                Ok(new) => hook = unsafe { Owned::new(new) },
                Err(e) => log!("the Win key hook was not renewed: {e}"),
            },
            // Mouse moves are frequent, so listen only while the Win key is down on its own.
            TAP if !STATE.get().tap_pending() => mouse = None,
            TAP if mouse.is_none() => {
                let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0) };
                mouse = hook.map(|h| unsafe { Owned::new(h) }).ok();
            }
            _ => {}
        }
    }
    drop(hook);
}

fn post(message: u32, value: usize) {
    unsafe {
        let _ = PostThreadMessageW(GetCurrentThreadId(), message, WPARAM(value), LPARAM(0));
    }
}

/// No allocation, locks or I/O in here. Every key press in Windows waits for it.
unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let swallow = code == HC_ACTION as i32
        && no_panic(false, || match unsafe { (lparam.0 as *const KBDLLHOOKSTRUCT).as_ref() } {
            Some(key) => handle(key),
            None => false,
        });
    if swallow { LRESULT(1) } else { unsafe { CallNextHookEx(None, code, wparam, lparam) } }
}

fn handle(key: &KBDLLHOOKSTRUCT) -> bool {
    if key.flags.contains(LLKHF_INJECTED) && key.dwExtraInfo == send::MARK {
        return false;
    }
    // Windows updates these only after the hook, so they describe the moment before this event.
    let held = Held {
        win: send::held(VK_LWIN) || send::held(VK_RWIN),
        other: send::held(VK_CONTROL) || send::held(VK_SHIFT) || send::held(VK_MENU),
        same: send::held(VIRTUAL_KEY(key.vkCode as u16)),
    };
    let event = Event { vk: key.vkCode, down: !key.flags.contains(LLKHF_UP), time: key.time, held };
    let before = STATE.get();
    let mut state = before;
    let mut action = state.key(&event, Claimed(CLAIMED.load(Ordering::Acquire)));
    if action.fire.is_some() && ui_hangs() {
        state = before;
        action = state.key(&event, Claimed::default());
    }
    // Saved before sending anything: SendInput calls this hook again.
    STATE.set(state);
    if state.tap_pending() != before.tap_pending() {
        post(TAP, 0);
    }
    if let Some(combo) = action.fire {
        // The mask is processed before this event continues, so Windows sees it inside the Win press.
        if held.win && !send::mask_win() {
            // Windows would open Start as well, so leave this one to Windows entirely.
            STATE.set(State::new());
            return false;
        }
        post(FIRE, combo as usize);
    }
    action.swallow
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam.0 as u32 != WM_MOUSEMOVE {
        let mut state = STATE.get();
        state.mouse();
        STATE.set(state);
        post(TAP, 0);
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}
