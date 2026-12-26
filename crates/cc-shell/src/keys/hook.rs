//! The thread that owns the keyboard hook. If it ends for any reason, Windows drops its hooks and every
//! key works as usual, because nothing we swallow ever needs a later event from us.

use super::machine::{Claimed, Event, Held, State};
use super::switching::{Press, Switch};
use super::{Combo, Switching, send};
use cc_base::{log, no_panic};
use std::cell::Cell;
use std::os::windows::io::AsRawHandle;
use std::sync::atomic::{AtomicIsize, AtomicU8, Ordering};
use std::sync::{OnceLock, mpsc};
use std::thread::{self, JoinHandle};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST, WaitForSingleObject,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetMessageW, GetWindowThreadProcessId, HC_ACTION, HHOOK, IsHungAppWindow, KBDLLHOOKSTRUCT,
    KillTimer, LLKHF_INJECTED, LLKHF_UP, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW, PostThreadMessageW, SetTimer,
    SetWindowsHookExW, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_LBUTTONDOWN, WM_MBUTTONDOWN, WM_MOUSEMOVE, WM_QUIT,
    WM_RBUTTONDOWN, WM_TIMER, WM_XBUTTONDOWN, WindowFromPoint,
};
use windows::core::{Error, Owned, Result};

/// `wParam` is the combo.
const FIRE: u32 = WM_APP;
/// The state changed, so the mouse hook or the timer may have to come or go.
const CHANGED: u32 = WM_APP + 1;
/// Time for a new hook, see [`Hook::renew`].
const RENEW: u32 = WM_APP + 2;
/// News about Alt+Tab. `wParam` is what [`pack`] made of it, `lParam` the session.
const SWITCH: u32 = WM_APP + 3;
/// See [`Hook::end_switching`]. `wParam` is the session.
const END: u32 = WM_APP + 4;

/// How often to look whether Alt is still down. Only during a session.
const LOOK_MS: u32 = 100;

static CLAIMED: AtomicU8 = AtomicU8::new(0);
/// The window of the thread that answers the combos, if it is known.
static UI: AtomicIsize = AtomicIsize::new(0);
/// Whether Windows should have this Alt+Tab.
static LEAVE: OnceLock<fn() -> bool> = OnceLock::new();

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

pub fn set_leave(leave: fn() -> bool) {
    LEAVE.get_or_init(|| leave);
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
    /// `fire` and `switch` run on the hook thread, outside the hook itself.
    pub fn start(fire: fn(Combo), switch: fn(Switching)) -> Result<Hook> {
        let (tell, ready) = mpsc::sync_channel(1);
        let thread = thread::Builder::new().name("win-key".into()).stack_size(256 * 1024).spawn(move || {
            no_panic((), || run(fire, switch, tell));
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

    pub fn end_switching(&self, session: u32) {
        unsafe {
            let _ = PostThreadMessageW(self.thread_id, END, WPARAM(session as usize), LPARAM(0));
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

fn run(fire: fn(Combo), switch: fn(Switching), tell: mpsc::SyncSender<Result<u32>>) {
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
    let mut timer = 0;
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
            SWITCH => {
                if let Some(what) = unpack(message.wParam.0) {
                    no_panic((), || switch(Switching { session: message.lParam.0 as u32, what }));
                }
            }
            END => {
                let mut state = STATE.get();
                if state.switching.session() == Some(message.wParam.0 as u32) {
                    state.switching.end();
                    set_state(state);
                }
            }
            // No keys arrive here while the lock screen or an admin window has them, so Alt may be up by now. The
            // hook runs on this very thread, so a release that it did see has already ended the session.
            WM_TIMER => {
                if !send::held(VK_MENU) || ui_hangs() {
                    cancel_switching();
                }
            }
            CHANGED => {
                let state = STATE.get();
                // Mouse moves are frequent, so listen only while a click means something.
                if !state.wants_mouse() {
                    mouse = None;
                } else if mouse.is_none() {
                    let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), None, 0) };
                    mouse = hook.map(|h| unsafe { Owned::new(h) }).ok();
                }
                let session = state.switching.session().is_some();
                if session && timer == 0 {
                    timer = unsafe { SetTimer(None, 0, LOOK_MS, None) };
                } else if !session && timer != 0 {
                    let _ = unsafe { KillTimer(None, timer) };
                    timer = 0;
                }
            }
            _ => {}
        }
    }
    drop(hook);
}

fn post(message: u32, value: usize, more: isize) {
    unsafe {
        let _ = PostThreadMessageW(GetCurrentThreadId(), message, WPARAM(value), LPARAM(more));
    }
}

fn set_state(state: State) {
    let before = STATE.replace(state);
    if (state.wants_mouse(), state.switching.session()) != (before.wants_mouse(), before.switching.session()) {
        post(CHANGED, 0, 0);
    }
}

fn cancel_switching() {
    let mut state = STATE.get();
    if let Some(session) = state.switching.session() {
        state.switching.end();
        set_state(state);
        post(SWITCH, pack(Switch::Cancel), session as isize);
    }
}

/// Into one number, as the hook may not allocate.
fn pack(what: Switch) -> usize {
    match what {
        Switch::Begin { back } => 1 | (back as usize) << 8,
        Switch::Commit => 2,
        Switch::Cancel => 3,
        Switch::Key(p) => {
            let flags = p.shift as usize | (p.ctrl as usize) << 1 | (p.repeat as usize) << 2;
            4 | flags << 8 | (p.vk as usize) << 16 | (p.scan as usize) << 32
        }
    }
}

fn unpack(value: usize) -> Option<Switch> {
    let flag = |i: usize| value >> (8 + i) & 1 != 0;
    match value & 0xFF {
        1 => Some(Switch::Begin { back: flag(0) }),
        2 => Some(Switch::Commit),
        3 => Some(Switch::Cancel),
        4 => {
            let (vk, scan) = ((value >> 16) as u16, (value >> 32) as u16);
            Some(Switch::Key(Press { vk, scan, shift: flag(0), ctrl: flag(1), repeat: flag(2) }))
        }
        _ => None,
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
        alt: send::held(VK_MENU),
        ctrl: send::held(VK_CONTROL),
        shift: send::held(VK_SHIFT),
        same: send::held(VIRTUAL_KEY(key.vkCode as u16)),
    };
    let (vk, scan, down) = (key.vkCode, key.scanCode, !key.flags.contains(LLKHF_UP));
    let event = Event { vk, scan, down, time: key.time, held };
    let before = STATE.get();
    let mut state = before;
    let mut action = state.key(&event, Claimed(CLAIMED.load(Ordering::Acquire)));
    let begins = matches!(action.switch, Some(Switch::Begin { .. }));
    let leave = || begins && LEAVE.get().is_some_and(|leave| leave());
    if (action.fire.is_some() || begins) && ui_hangs() || leave() {
        state = before;
        action = state.key(&event, Claimed::default());
    }
    // Saved before sending anything: SendInput calls this hook again.
    set_state(state);
    if let Some(what) = action.switch {
        if action.mask {
            send::mask();
        }
        post(SWITCH, pack(what), state.switching.number() as isize);
    }
    if let Some(combo) = action.fire {
        // The mask is processed before this event continues, so Windows sees it inside the Win press.
        if held.win && !send::mask() {
            // Windows would open Start as well, so leave this one to Windows entirely.
            set_state(State::new());
            return false;
        }
        post(FIRE, combo as usize, 0);
    }
    action.swallow
}

unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && wparam.0 as u32 != WM_MOUSEMOVE {
        let mut state = STATE.get();
        state.mouse();
        set_state(state);
        let down = [WM_LBUTTONDOWN, WM_RBUTTONDOWN, WM_MBUTTONDOWN, WM_XBUTTONDOWN].contains(&(wparam.0 as u32));
        // A click on another program is a choice too.
        if down
            && state.switching.session().is_some()
            && let Some(mouse) = unsafe { (lparam.0 as *const MSLLHOOKSTRUCT).as_ref() }
            && !is_ours(mouse.pt)
        {
            cancel_switching();
        }
    }
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// Whether a window of this program is at this place.
fn is_ours(at: POINT) -> bool {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(WindowFromPoint(at), Some(&mut pid)) };
    pid == std::process::id()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn news_survives_the_trip_through_a_message() {
        let key = Press { vk: 0xFE, scan: 0xE05B, shift: false, ctrl: true, repeat: false };
        let other = Press { vk: 0x09, scan: 0x0F, shift: true, ctrl: false, repeat: true };
        let begins = [Switch::Begin { back: true }, Switch::Begin { back: false }];
        for what in [Switch::Key(key), Switch::Key(other), Switch::Commit, Switch::Cancel].into_iter().chain(begins) {
            assert_eq!(unpack(pack(what)), Some(what));
        }
        assert_eq!(unpack(0), None);
    }
}
